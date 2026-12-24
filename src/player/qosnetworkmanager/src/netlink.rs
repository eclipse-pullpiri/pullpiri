/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Blocking rtnetlink client replacing the `tc` (qdisc/class) and `ip route` (nsenter) child processes.
//! Requests carry the same kernel attributes as the CLI, but no process is forked or executed.
use crate::borrowing::ClassStat;
use netlink_packet_core::{
    DefaultNla, NetlinkMessage, NetlinkPayload, Nla, NLM_F_ACK, NLM_F_CREATE, NLM_F_DUMP,
    NLM_F_EXCL, NLM_F_REPLACE, NLM_F_REQUEST,
};
use netlink_packet_route::route::{
    RouteAddress, RouteAttribute, RouteHeader, RouteMessage, RouteProtocol, RouteScope, RouteType,
};
use netlink_packet_route::tc::{TcAttribute, TcHandle, TcMessage, TcOption, TcStats2, TcXstats};
use netlink_packet_route::{AddressFamily, RouteNetlinkMessage};
use netlink_sys::{protocols::NETLINK_ROUTE, Socket};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::Ipv4Addr;

const TCA_HTB_PARMS: u16 = 1;
const TCA_HTB_INIT: u16 = 2;
const TCA_HTB_RATE64: u16 = 6;
const TCA_HTB_CEIL64: u16 = 7;
const HTB_VERSION: u32 = 3;
const HTB_RATE2QUANTUM: u32 = 10;
// Burst buffer of a class: its rate over `HTB_BURST_MS` milliseconds, but at least two full frames.
const HTB_BURST_MS: u64 = 5;
const HTB_BURST_MIN_BYTES: u64 = 3000;
// Explicit DRR quantum: rate / r2q bounded to one MTU .. 60 kB, so the kernel does not warn about a
// quantum that is too small (64 kbit/s preempted floors) or too big (fast links).
const HTB_QUANTUM_MIN: u64 = 1500;
const HTB_QUANTUM_MAX: u64 = 60_000;
pub(crate) const HTB_DEFAULT_MINOR: u16 = 0x10;
pub(crate) const HTB_PARENT_MINOR: u16 = 0x20;
const LINKLAYER_ETHERNET: u8 = 1;

pub(crate) struct Netlink {
    sock: Socket,
    seq: u32,
}

impl Netlink {
    /// Open a NETLINK_ROUTE socket in the network namespace of the calling thread.
    pub(crate) fn open() -> Result<Self, String> {
        let mut sock = Socket::new(NETLINK_ROUTE).map_err(|e| format!("netlink socket: {e}"))?;
        sock.bind_auto().map_err(|e| format!("netlink bind: {e}"))?;
        Ok(Netlink { sock, seq: 0 })
    }

    // Send one request and collect the answer until ACK/NACK or the end of a dump.
    fn request(
        &mut self,
        msg: RouteNetlinkMessage,
        flags: u16,
    ) -> Result<Vec<RouteNetlinkMessage>, String> {
        self.seq += 1;
        let mut req = NetlinkMessage::from(msg);
        req.header.flags = NLM_F_REQUEST | flags;
        req.header.sequence_number = self.seq;
        req.finalize();
        let mut out = vec![0u8; req.buffer_len()];
        req.serialize(&mut out);
        self.sock
            .send(&out, 0)
            .map_err(|e| format!("netlink send: {e}"))?;
        let mut answers = Vec::new();
        let mut rx = vec![0u8; 1 << 16];
        loop {
            let n = self
                .sock
                .recv(&mut &mut rx[..], 0)
                .map_err(|e| format!("netlink recv: {e}"))?;
            let mut at = 0;
            while at < n {
                let m = NetlinkMessage::<RouteNetlinkMessage>::deserialize(&rx[at..n])
                    .map_err(|e| format!("netlink decode: {e}"))?;
                let len = m.header.length as usize;
                if len < 16 {
                    return Err("netlink: malformed message length".into());
                }
                at += (len + 3) & !3;
                if m.header.sequence_number != self.seq {
                    continue;
                }
                match m.payload {
                    NetlinkPayload::InnerMessage(inner) => answers.push(inner),
                    NetlinkPayload::Done(_) => return Ok(answers),
                    NetlinkPayload::Error(e) => {
                        return match e.code {
                            None => Ok(answers),
                            Some(_) => Err(e.to_io().to_string()),
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn qdisc_dump(&mut self, ifindex: i32) -> Result<Vec<TcMessage>, String> {
        let msg = RouteNetlinkMessage::GetQueueDiscipline(TcMessage::with_index(ifindex));
        Ok(self
            .request(msg, NLM_F_DUMP)?
            .into_iter()
            .filter_map(|m| match m {
                RouteNetlinkMessage::NewQueueDiscipline(t) if t.header.index == ifindex => Some(t),
                _ => None,
            })
            .collect())
    }

    fn class_dump(&mut self, ifindex: i32) -> Result<Vec<TcMessage>, String> {
        let msg = RouteNetlinkMessage::GetTrafficClass(TcMessage::with_index(ifindex));
        Ok(self
            .request(msg, NLM_F_DUMP)?
            .into_iter()
            .filter_map(|m| match m {
                RouteNetlinkMessage::NewTrafficClass(t) if t.header.index == ifindex => Some(t),
                _ => None,
            })
            .collect())
    }

    fn qdisc_new(
        &mut self,
        ifindex: i32,
        parent: TcHandle,
        handle: TcHandle,
        attributes: Vec<TcAttribute>,
        flags: u16,
    ) -> Result<(), String> {
        let mut t = TcMessage::with_index(ifindex);
        t.header.parent = parent;
        t.header.handle = handle;
        t.attributes = attributes;
        self.request(
            RouteNetlinkMessage::NewQueueDiscipline(t),
            NLM_F_ACK | flags,
        )
        .map(|_| ())
    }

    fn class_new(
        &mut self,
        ifindex: i32,
        parent: TcHandle,
        handle: TcHandle,
        attributes: Vec<TcAttribute>,
    ) -> Result<(), String> {
        let mut t = TcMessage::with_index(ifindex);
        t.header.parent = parent;
        t.header.handle = handle;
        t.attributes = attributes;
        // CREATE without EXCL creates the class or changes it in place.
        self.request(
            RouteNetlinkMessage::NewTrafficClass(t),
            NLM_F_ACK | NLM_F_CREATE,
        )
        .map(|_| ())
    }

    fn class_del(
        &mut self,
        ifindex: i32,
        parent: TcHandle,
        handle: TcHandle,
    ) -> Result<(), String> {
        let mut t = TcMessage::with_index(ifindex);
        t.header.parent = parent;
        t.header.handle = handle;
        self.request(RouteNetlinkMessage::DelTrafficClass(t), NLM_F_ACK)
            .map(|_| ())
    }

    fn qdisc_del(
        &mut self,
        ifindex: i32,
        parent: TcHandle,
        handle: TcHandle,
    ) -> Result<(), String> {
        let mut t = TcMessage::with_index(ifindex);
        t.header.parent = parent;
        t.header.handle = handle;
        self.request(RouteNetlinkMessage::DelQueueDiscipline(t), NLM_F_ACK)
            .map(|_| ())
    }
}

/// Parse `7a:10` / `999:` into a tc handle (hexadecimal, empty minor = 0).
pub(crate) fn parse_handle(text: &str) -> Result<TcHandle, String> {
    let (major, minor) = text.split_once(':').ok_or("Invalid tc handle")?;
    let hex = |v: &str| {
        if v.is_empty() {
            Ok(0)
        } else {
            u16::from_str_radix(v, 16).map_err(|_| "Invalid tc handle".to_string())
        }
    };
    Ok(TcHandle {
        major: hex(major)?,
        minor: hex(minor)?,
    })
}

fn ifindex(dev: &str) -> Result<i32, String> {
    nix::net::if_::if_nametoindex(dev)
        .map(|i| i as i32)
        .map_err(|e| format!("{dev}: {e}"))
}

// Raw TCA_OPTIONS payload of qdiscs and classes that netlink-packet-route does not decode (htb).
fn raw_options(attributes: &[TcAttribute]) -> Vec<u8> {
    for a in attributes {
        if let TcAttribute::Options(options) = a {
            if let Some(TcOption::Other(nla)) = options.first() {
                let mut value = vec![0u8; nla.value_len()];
                nla.emit_value(&mut value);
                return value;
            }
        }
    }
    Vec::new()
}

// Walk nested NLAs of a TCA_OPTIONS payload: (type, value).
fn nested(value: &[u8]) -> Vec<(u16, &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 4 <= value.len() {
        let len = u16::from_ne_bytes([value[at], value[at + 1]]) as usize;
        let kind = u16::from_ne_bytes([value[at + 2], value[at + 3]]) & 0x3fff;
        if len < 4 || at + len > value.len() {
            break;
        }
        out.push((kind, &value[at + 4..at + len]));
        at += (len + 3) & !3;
    }
    out
}

/// HTB class (rate, ceil, prio) as reported by the kernel; rates are bytes per second.
fn htb_class_params(attributes: &[TcAttribute]) -> Option<(u64, u64, u32)> {
    let raw = raw_options(attributes);
    let word = |v: &[u8], at: usize| -> Option<u32> {
        Some(u32::from_ne_bytes(v.get(at..at + 4)?.try_into().ok()?))
    };
    let (mut rate, mut ceil, mut prio) = (None, None, 0);
    for (kind, value) in nested(&raw) {
        match kind {
            // tc_htb_opt: rate spec (12) | ceil spec (12) | buffer | cbuffer | quantum | level | prio
            TCA_HTB_PARMS if value.len() >= 44 => {
                rate = rate.or(word(value, 8).map(u64::from));
                ceil = ceil.or(word(value, 20).map(u64::from));
                prio = word(value, 40)?;
            }
            TCA_HTB_RATE64 if value.len() >= 8 => {
                rate = Some(u64::from_ne_bytes(value[..8].try_into().ok()?));
            }
            TCA_HTB_CEIL64 if value.len() >= 8 => {
                ceil = Some(u64::from_ne_bytes(value[..8].try_into().ok()?));
            }
            _ => {}
        }
    }
    Some((rate?, ceil?, prio))
}

fn kind(attributes: &[TcAttribute]) -> String {
    attributes
        .iter()
        .find_map(|a| match a {
            TcAttribute::Kind(k) => Some(k.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// Same shape as `tc -j qdisc show`: kind, handle (`7a:`), parent (`root` or `7a:10`).
pub(crate) fn qdisc_json(dev: &str) -> Result<Vec<Value>, String> {
    let index = ifindex(dev)?;
    let mut nl = Netlink::open()?;
    Ok(nl
        .qdisc_dump(index)?
        .into_iter()
        .map(|q| {
            let h = q.header.handle;
            let p = q.header.parent;
            let parent = if p == TcHandle::ROOT {
                "root".to_string()
            } else {
                format!("{:x}:{:x}", p.major, p.minor)
            };
            json!({"kind":kind(&q.attributes),"handle":format!("{:x}:", h.major),"parent":parent})
        })
        .collect())
}

/// Queues on the device that are not placeholders (`noqueue`, `clsact`, ingress).
pub(crate) fn has_foreign_root(dev: &str) -> Result<bool, String> {
    Ok(qdisc_json(dev)?
        .iter()
        .any(|q| !matches!(q["kind"].as_str(), Some("noqueue" | "clsact" | "ingress"))))
}

/// Whether the owned `htb <major>:` root queue exists.
pub(crate) fn has_htb_root(dev: &str, major: u16) -> Result<bool, String> {
    Ok(qdisc_json(dev)?.iter().any(|q| {
        q["kind"] == "htb" && q["handle"] == format!("{major:x}:") && q["parent"] == "root"
    }))
}

/// `tc qdisc add|replace dev D root handle M: htb default 10 r2q 10`.
/// Unclassified traffic falls into class `M:10`; eBPF sets `skb->priority` to `M:<slot+1>` for Models.
pub(crate) fn htb_root(dev: &str, major: u16, replace: bool) -> Result<(), String> {
    let index = ifindex(dev)?;
    let mut glob = Vec::with_capacity(20);
    glob.extend(HTB_VERSION.to_ne_bytes());
    glob.extend(HTB_RATE2QUANTUM.to_ne_bytes());
    glob.extend(u32::from(HTB_DEFAULT_MINOR).to_ne_bytes());
    glob.extend(0u32.to_ne_bytes()); // debug
    glob.extend(0u32.to_ne_bytes()); // direct_pkts
    let attributes = vec![
        TcAttribute::Kind("htb".into()),
        TcAttribute::Options(vec![TcOption::Other(DefaultNla::new(TCA_HTB_INIT, glob))]),
    ];
    let flags = if replace {
        NLM_F_CREATE | NLM_F_REPLACE
    } else {
        NLM_F_CREATE | NLM_F_EXCL
    };
    Netlink::open()?.qdisc_new(
        index,
        TcHandle::ROOT,
        TcHandle { major, minor: 0 },
        attributes,
        flags,
    )
}

/// DRR quantum (bytes) of a class running at `rate` bytes/s.
pub(crate) fn htb_quantum(rate: u64) -> u32 {
    (rate / u64::from(HTB_RATE2QUANTUM)).clamp(HTB_QUANTUM_MIN, HTB_QUANTUM_MAX) as u32
}

/// Encode `htb rate <kbit>kbit ceil <kbit>kbit prio <n>` (rates in bytes/s = kbit * 125).
pub(crate) fn htb_options(rate_kbit: u64, ceil_kbit: u64, prio: u32) -> Vec<TcOption> {
    let rate = rate_kbit * 125;
    let ceil = ceil_kbit.max(rate_kbit) * 125;
    let spec = |r: u64| {
        let mut v = vec![0u8, LINKLAYER_ETHERNET]; // cell_log, linklayer
        v.extend(0u16.to_ne_bytes()); // overhead
        v.extend(0i16.to_ne_bytes()); // cell_align
        v.extend(0u16.to_ne_bytes()); // mpu
        v.extend((r.min(u64::from(u32::MAX)) as u32).to_ne_bytes());
        v
    };
    // Kernel buffers are in psched ticks of 64 ns: time to send one burst at the class rate.
    let ticks = |r: u64| {
        let burst = (r * HTB_BURST_MS / 1000).max(HTB_BURST_MIN_BYTES);
        (u128::from(burst) * 1_000_000_000 / u128::from(r.max(1)) / 64).min(u128::from(u32::MAX))
            as u32
    };
    let mut parms = spec(rate);
    parms.extend(spec(ceil));
    parms.extend(ticks(rate).to_ne_bytes()); // buffer
    parms.extend(ticks(ceil).to_ne_bytes()); // cbuffer
    parms.extend(htb_quantum(rate).to_ne_bytes());
    parms.extend(0u32.to_ne_bytes()); // level
    parms.extend(prio.to_ne_bytes());
    let mut options = vec![TcOption::Other(DefaultNla::new(TCA_HTB_PARMS, parms))];
    if rate > u64::from(u32::MAX) {
        options.push(TcOption::Other(DefaultNla::new(
            TCA_HTB_RATE64,
            rate.to_ne_bytes().to_vec(),
        )));
    }
    if ceil > u64::from(u32::MAX) {
        options.push(TcOption::Other(DefaultNla::new(
            TCA_HTB_CEIL64,
            ceil.to_ne_bytes().to_vec(),
        )));
    }
    options
}

/// `tc class add|change dev D parent P classid C htb rate R ceil C prio N` (creates or changes in place).
pub(crate) fn htb_class(
    dev: &str,
    parent: &str,
    classid: &str,
    rate_kbit: u64,
    ceil_kbit: u64,
    prio: u32,
) -> Result<(), String> {
    let attributes = vec![
        TcAttribute::Kind("htb".into()),
        TcAttribute::Options(htb_options(rate_kbit, ceil_kbit, prio)),
    ];
    Netlink::open()?.class_new(
        ifindex(dev)?,
        parse_handle(parent)?,
        parse_handle(classid)?,
        attributes,
    )
}

/// `tc qdisc add dev D parent P handle H fq_codel` (default target 5 ms, interval 100 ms, ECN on).
pub(crate) fn fq_codel_leaf(dev: &str, parent: &str, handle: &str) -> Result<(), String> {
    Netlink::open()?.qdisc_new(
        ifindex(dev)?,
        parse_handle(parent)?,
        parse_handle(handle)?,
        vec![TcAttribute::Kind("fq_codel".into())],
        NLM_F_CREATE | NLM_F_EXCL,
    )
}

/// `tc class del dev D classid C` (its leaf qdisc is released with it).
pub(crate) fn del_class(dev: &str, parent: &str, classid: &str) -> Result<(), String> {
    Netlink::open()?.class_del(ifindex(dev)?, parse_handle(parent)?, parse_handle(classid)?)
}

/// HTB classes of the device: `classId` (`7a:1`), `parent`, `rate`/`ceil` (bytes/s) and `prio`.
/// Leaf qdiscs such as fq_codel expose internal classes of their own; those are not returned.
pub(crate) fn class_json(dev: &str) -> Result<Vec<Value>, String> {
    let index = ifindex(dev)?;
    let mut nl = Netlink::open()?;
    Ok(nl
        .class_dump(index)?
        .into_iter()
        .filter(|c| kind(&c.attributes) == "htb")
        .map(|c| {
            let h = c.header.handle;
            let p = c.header.parent;
            // A class directly below the qdisc reports TC_H_ROOT as its parent (`tc` prints `root`).
            let parent = if p == TcHandle::ROOT {
                "root".to_string()
            } else {
                format!("{:x}:{:x}", p.major, p.minor)
            };
            let mut v = json!({"classId":format!("{:x}:{:x}", h.major, h.minor),"parent":parent});
            if let Some((rate, ceil, prio)) = htb_class_params(&c.attributes) {
                v["rate"] = json!(rate);
                v["ceil"] = json!(ceil);
                v["prio"] = json!(prio);
            }
            v
        })
        .collect())
}

/// Test helper: HTB root, one parent class `<major>:20` and leaf classes with fq_codel.
#[cfg(test)]
pub(crate) fn htb_tree(
    dev: &str,
    major: u16,
    minors: &[u16],
    rate_kbit: u64,
) -> Result<(), String> {
    htb_root(dev, major, false)?;
    let parent = format!("{major:x}:{HTB_PARENT_MINOR:x}");
    htb_class(
        dev,
        &format!("{major:x}:"),
        &parent,
        rate_kbit * 4,
        rate_kbit * 4,
        0,
    )?;
    for minor in minors {
        let class = format!("{major:x}:{minor:x}");
        htb_class(dev, &parent, &class, rate_kbit, rate_kbit * 4, 1)?;
        fq_codel_leaf(dev, &class, &format!("{:x}:", 0x100 + minor))?;
    }
    Ok(())
}

/// `tc qdisc del dev D root handle M:` (parent `root`) or a leaf (`parent`, `handle`).
pub(crate) fn del_qdisc(dev: &str, parent: &str, handle: &str) -> Result<(), String> {
    let parent = if parent == "root" {
        TcHandle::ROOT
    } else {
        parse_handle(parent)?
    };
    Netlink::open()?.qdisc_del(ifindex(dev)?, parent, parse_handle(handle)?)
}

/// `lends` and `borrows` of a `tc_htb_xstats` blob (native endian u32 each); None when it is too short.
fn htb_xstats(v: &[u8]) -> Option<(u64, u64)> {
    let word = |i: usize| -> Option<u64> {
        let b: [u8; 4] = v.get(i..i + 4)?.try_into().ok()?;
        Some(u64::from(u32::from_ne_bytes(b)))
    };
    Some((word(0)?, word(4)?))
}

/// Kernel counters per HTB class, keyed like `tc -s class show` (`7a:1`).
pub(crate) fn class_stats(dev: &str) -> Result<BTreeMap<String, ClassStat>, String> {
    let index = ifindex(dev)?;
    let mut nl = Netlink::open()?;
    let mut out = BTreeMap::new();
    for c in nl.class_dump(index)? {
        if kind(&c.attributes) != "htb" {
            continue;
        }
        let mut stat = ClassStat::default();
        let mut seen = false;
        for a in &c.attributes {
            // struct tc_htb_xstats { u32 lends; u32 borrows; u32 giants; s32 tokens; s32 ctokens; }
            if let TcAttribute::Xstats(TcXstats::Other(v)) = a {
                if let Some((lends, borrows)) = htb_xstats(v) {
                    stat.lended = lends;
                    stat.borrowed = borrows;
                }
            }
            if let TcAttribute::Stats2(list) = a {
                for s in list {
                    match s {
                        TcStats2::Basic(b) => {
                            stat.bytes = b.bytes;
                            seen = true;
                        }
                        TcStats2::Queue(q) => {
                            stat.backlog = u64::from(q.backlog);
                            stat.drops = u64::from(q.drops);
                            stat.overlimits = u64::from(q.overlimits);
                        }
                        _ => {}
                    }
                }
            }
        }
        if seen {
            let h = c.header.handle;
            out.insert(format!("{:x}:{:x}", h.major, h.minor), stat);
        }
    }
    Ok(out)
}

/// Sent bytes per HTB class.
#[cfg(test)]
pub(crate) fn class_bytes(dev: &str) -> Result<BTreeMap<String, u64>, String> {
    Ok(class_stats(dev)?
        .into_iter()
        .map(|(k, v)| (k, v.bytes))
        .collect())
}

fn default_routes(nl: &mut Netlink) -> Result<Vec<(RouteMessage, Option<Ipv4Addr>)>, String> {
    let mut request = RouteMessage::default();
    request.header.address_family = AddressFamily::Inet;
    let answers = nl.request(RouteNetlinkMessage::GetRoute(request), NLM_F_DUMP)?;
    Ok(answers
        .into_iter()
        .filter_map(|m| match m {
            RouteNetlinkMessage::NewRoute(r)
                if r.header.destination_prefix_length == 0
                    && r.header.table == RouteHeader::RT_TABLE_MAIN
                    && r.header.kind == RouteType::Unicast =>
            {
                let gateway = r.attributes.iter().find_map(|a| match a {
                    RouteAttribute::Gateway(RouteAddress::Inet(ip)) => Some(*ip),
                    _ => None,
                });
                Some((r, gateway))
            }
            _ => None,
        })
        .collect())
}

fn route_default_in_current_ns(gateway: Ipv4Addr) -> Result<(), String> {
    let mut nl = Netlink::open()?;
    let routes = default_routes(&mut nl)?;
    if routes.len() == 1 && routes[0].1 == Some(gateway) {
        return Ok(());
    }
    for (route, _) in routes {
        nl.request(RouteNetlinkMessage::DelRoute(route), NLM_F_ACK)?;
    }
    let mut route = RouteMessage::default();
    route.header.address_family = AddressFamily::Inet;
    route.header.table = RouteHeader::RT_TABLE_MAIN;
    route.header.protocol = RouteProtocol::Boot;
    route.header.scope = RouteScope::Universe;
    route.header.kind = RouteType::Unicast;
    route
        .attributes
        .push(RouteAttribute::Gateway(RouteAddress::Inet(gateway)));
    nl.request(
        RouteNetlinkMessage::NewRoute(route),
        NLM_F_ACK | NLM_F_CREATE | NLM_F_REPLACE,
    )
    .map(|_| ())
}

/// `nsenter -t PID -n ip route replace default via GW` without a child process.
/// setns affects only the calling thread, so a short-lived dedicated thread joins the namespace;
/// the netlink socket it opens stays bound to that namespace.
pub(crate) fn route_default_via(pid: i64, gateway: &str) -> Result<(), String> {
    let gateway: Ipv4Addr = gateway.parse().map_err(|_| "Invalid WAN gateway")?;
    std::thread::spawn(move || {
        let ns = std::fs::File::open(format!("/proc/{pid}/ns/net"))
            .map_err(|e| format!("open netns of {pid}: {e}"))?;
        nix::sched::setns(&ns, nix::sched::CloneFlags::CLONE_NEWNET)
            .map_err(|e| format!("setns {pid}: {e}"))?;
        route_default_in_current_ns(gateway)
    })
    .join()
    .map_err(|_| "netns thread panicked".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_are_parsed_as_hex_with_optional_minor() {
        assert_eq!(
            parse_handle("7a:10").unwrap(),
            TcHandle {
                major: 0x7a,
                minor: 0x10
            }
        );
        assert_eq!(
            parse_handle("999:").unwrap(),
            TcHandle {
                major: 0x999,
                minor: 0
            }
        );
        assert!(parse_handle("zz").is_err());
    }

    // Encode the options like the kernel reports them (TCA_OPTIONS payload of nested NLAs) and decode them again.
    fn roundtrip(rate_kbit: u64, ceil_kbit: u64, prio: u32) -> Option<(u64, u64, u32)> {
        let mut payload = Vec::new();
        for o in htb_options(rate_kbit, ceil_kbit, prio) {
            if let TcOption::Other(n) = o {
                let mut v = vec![0u8; n.value_len()];
                n.emit_value(&mut v);
                payload.extend(((v.len() + 4) as u16).to_ne_bytes());
                payload.extend(n.kind().to_ne_bytes());
                payload.extend(v);
                while payload.len() % 4 != 0 {
                    payload.push(0);
                }
            }
        }
        let attributes = vec![TcAttribute::Options(vec![TcOption::Other(
            DefaultNla::new(2, payload),
        )])];
        htb_class_params(&attributes)
    }

    #[test]
    fn htb_class_is_read_back_from_encoded_options() {
        assert_eq!(roundtrip(8000, 16000, 2), Some((1_000_000, 2_000_000, 2)));
        // ceil never drops below rate
        assert_eq!(roundtrip(8000, 1, 0), Some((1_000_000, 1_000_000, 0)));
    }

    #[test]
    fn rates_around_the_32_bit_limit_use_rate64_and_ceil64() {
        // u32::MAX bytes/s = 34_359_738 kbit/s: below it the 32-bit field carries the value, above it RATE64/CEIL64.
        let below = 34_359_000;
        let above = 40_000_000;
        assert_eq!(htb_options(below, below, 0).len(), 1);
        assert_eq!(htb_options(above, above, 0).len(), 3);
        assert_eq!(htb_options(below, above, 0).len(), 2);
        assert_eq!(
            roundtrip(below, below, 1),
            Some((below * 125, below * 125, 1))
        );
        assert_eq!(
            roundtrip(above, above, 1),
            Some((above * 125, above * 125, 1))
        );
        assert_eq!(
            roundtrip(below, above, 3),
            Some((below * 125, above * 125, 3))
        );
        // 40 and 50 Gbit/s
        assert_eq!(
            roundtrip(50_000_000, 50_000_000, 0),
            Some((6_250_000_000, 6_250_000_000, 0))
        );
    }

    #[test]
    fn htb_xstats_reads_lends_and_borrows() {
        let mut v = 7u32.to_ne_bytes().to_vec();
        v.extend(9u32.to_ne_bytes());
        v.extend([0u8; 12]);
        assert_eq!(htb_xstats(&v), Some((7, 9)));
        assert_eq!(htb_xstats(&v[..6]), None);
    }

    #[test]
    fn quantum_is_bounded_to_one_mtu_and_sixty_kilobytes() {
        assert_eq!(htb_quantum(1_000), 1_500); // 8 kbit/s: kernel would compute 100 B
        assert_eq!(htb_quantum(8_000), 1_500); // 64 kbit/s floor: kernel would compute 800 B
        assert_eq!(htb_quantum(15_000), 1_500);
        assert_eq!(htb_quantum(500_000), 50_000);
        assert_eq!(htb_quantum(875_000), 60_000);
        assert_eq!(htb_quantum(6_250_000_000), 60_000); // 50 Gbit/s
    }

    // Needs CAP_NET_ADMIN: run with `unshare -Urn cargo test -p qosnetworkmanager -- --ignored`.
    #[test]
    #[ignore]
    fn kernel_accepts_htb_and_fq_codel_and_reports_them_back() {
        let dev = "lo";
        htb_root(dev, 0x7a, false).unwrap();
        assert!(has_htb_root(dev, 0x7a).unwrap());
        assert!(!has_foreign_root(dev).map(|f| !f).unwrap());
        htb_class(dev, "7a:", "7a:20", 32_000, 32_000, 0).unwrap();
        htb_class(dev, "7a:20", "7a:1", 8000, 16000, 1).unwrap();
        fq_codel_leaf(dev, "7a:1", "100:").unwrap();
        htb_class(dev, "7a:20", "7a:1", 16000, 32000, 1).unwrap();
        let classes = class_json(dev).unwrap();
        let c = classes.iter().find(|c| c["classId"] == "7a:1").unwrap();
        assert_eq!(c["rate"], 2_000_000);
        assert_eq!(c["ceil"], 4_000_000);
        assert_eq!(c["prio"], 1);
        assert_eq!(c["parent"], "7a:20");
        // The class below the qdisc is reported with parent `root`, which the readback must accept.
        let top = classes.iter().find(|c| c["classId"] == "7a:20").unwrap();
        assert_eq!(top["parent"], "root");
        let q = qdisc_json(dev).unwrap();
        assert!(q
            .iter()
            .any(|q| q["parent"] == "7a:1" && q["kind"] == "fq_codel"));
        assert!(q
            .iter()
            .any(|q| q["parent"] == "7a:1" && q["handle"] == "100:"));
        // fq_codel exposes classes of its own; only the HTB classes are returned.
        assert!(classes
            .iter()
            .all(|c| c["classId"].as_str().unwrap().starts_with("7a:")));
        let stats = class_stats(dev).unwrap();
        assert!(stats.contains_key("7a:1") && class_bytes(dev).unwrap().contains_key("7a:1"));
        // Removing the class releases its leaf qdisc in the kernel.
        del_class(dev, "7a:20", "7a:1").unwrap();
        assert!(!qdisc_json(dev)
            .unwrap()
            .iter()
            .any(|q| q["parent"] == "7a:1"));
        del_qdisc(dev, "root", "7a:").unwrap();
        assert!(!has_htb_root(dev, 0x7a).unwrap());
    }
}
