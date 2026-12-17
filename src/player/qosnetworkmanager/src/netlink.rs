/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Blocking rtnetlink client replacing the `tc` (qdisc/class) and `ip route` (nsenter) child processes.
//! Requests carry the same kernel attributes as the CLI, but no process is forked or executed.
use netlink_packet_core::{
    DefaultNla, NetlinkMessage, NetlinkPayload, Nla, NLM_F_ACK, NLM_F_CREATE, NLM_F_DUMP,
    NLM_F_EXCL, NLM_F_REPLACE, NLM_F_REQUEST,
};
use netlink_packet_route::route::{
    RouteAddress, RouteAttribute, RouteHeader, RouteMessage, RouteProtocol, RouteScope, RouteType,
};
use netlink_packet_route::tc::{TcAttribute, TcHandle, TcMessage, TcOption, TcStats2};
use netlink_packet_route::{AddressFamily, RouteNetlinkMessage};
use netlink_sys::{protocols::NETLINK_ROUTE, Socket};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::Ipv4Addr;

const TCA_OPTIONS: u16 = 2;
const TCA_TBF_PARMS: u16 = 1;
const TCA_TBF_RATE64: u16 = 4;
const TBF_LIMIT_BYTES: u32 = 262_144;
const TBF_BURST_BYTES: u64 = 1600;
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

// Raw TCA_OPTIONS payload of qdiscs that netlink-packet-route does not decode (prio, tbf).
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

/// TBF rate in bytes per second as reported by the kernel.
fn tbf_rate(attributes: &[TcAttribute]) -> Option<u64> {
    let raw = raw_options(attributes);
    let mut rate = None;
    for (kind, value) in nested(&raw) {
        if kind == TCA_TBF_PARMS && value.len() >= 12 {
            rate = Some(u64::from(u32::from_ne_bytes(value[8..12].try_into().ok()?)));
        }
        if kind == TCA_TBF_RATE64 && value.len() >= 8 {
            return Some(u64::from_ne_bytes(value[..8].try_into().ok()?));
        }
    }
    rate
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

/// Same shape as `tc -j qdisc show`: kind, handle (`7a:`), parent (`root` or `7a:10`), options.rate (bytes/s).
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
            let mut v = json!({"kind":kind(&q.attributes),"handle":format!("{:x}:", h.major),"parent":parent});
            if let Some(rate) = tbf_rate(&q.attributes) {
                v["options"] = json!({ "rate": rate });
            }
            v
        })
        .collect())
}

/// Queues on the device that are not placeholders (`noqueue`, `clsact`, ingress).
pub(crate) fn has_foreign_root(dev: &str) -> Result<bool, String> {
    Ok(qdisc_json(dev)?
        .iter()
        .any(|q| !matches!(q["kind"].as_str(), Some("noqueue" | "clsact" | "ingress"))))
}

/// Whether the owned `prio <major>:` root queue exists.
pub(crate) fn has_prio_root(dev: &str, major: u16) -> Result<bool, String> {
    Ok(qdisc_json(dev)?.iter().any(|q| {
        q["kind"] == "prio" && q["handle"] == format!("{major:x}:") && q["parent"] == "root"
    }))
}

/// `tc qdisc add|replace dev D root handle M: prio bands 16 priomap 15 x16`.
pub(crate) fn prio_root(dev: &str, major: u16, replace: bool) -> Result<(), String> {
    let index = ifindex(dev)?;
    let mut qopt = 16i32.to_ne_bytes().to_vec();
    qopt.extend([15u8; 16]);
    let attributes = vec![
        TcAttribute::Kind("prio".into()),
        TcAttribute::Other(DefaultNla::new(TCA_OPTIONS, qopt)),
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

/// Encode `tbf rate <kbit>kbit burst 1600 limit 262144` (rate in bytes/s = kbit * 125).
pub(crate) fn tbf_options(rate_kbit: u64) -> Vec<TcOption> {
    let rate = rate_kbit * 125;
    let mut parms = Vec::with_capacity(36);
    parms.extend([0u8, LINKLAYER_ETHERNET]); // rate spec: cell_log, linklayer
    parms.extend(0u16.to_ne_bytes()); // overhead
    parms.extend(0i16.to_ne_bytes()); // cell_align
    parms.extend(0u16.to_ne_bytes()); // mpu
    parms.extend((rate.min(u64::from(u32::MAX)) as u32).to_ne_bytes());
    parms.extend([0u8; 12]); // peakrate unused
    parms.extend(TBF_LIMIT_BYTES.to_ne_bytes());
    // Kernel buffer is in psched ticks of 64 ns.
    let ticks = (u128::from(TBF_BURST_BYTES) * 1_000_000_000 / u128::from(rate.max(1)) / 64)
        .min(u128::from(u32::MAX)) as u32;
    parms.extend(ticks.to_ne_bytes());
    parms.extend(0u32.to_ne_bytes()); // mtu unused
    let mut options = vec![TcOption::Other(DefaultNla::new(TCA_TBF_PARMS, parms))];
    if rate > u64::from(u32::MAX) {
        options.push(TcOption::Other(DefaultNla::new(
            TCA_TBF_RATE64,
            rate.to_ne_bytes().to_vec(),
        )));
    }
    options
}

/// `tc qdisc add|change dev D parent P handle H tbf ...`.
pub(crate) fn tbf_leaf(
    dev: &str,
    parent: &str,
    handle: &str,
    rate_kbit: u64,
    change: bool,
) -> Result<(), String> {
    let index = ifindex(dev)?;
    let attributes = vec![
        TcAttribute::Kind("tbf".into()),
        TcAttribute::Options(tbf_options(rate_kbit)),
    ];
    let flags = if change { 0 } else { NLM_F_CREATE | NLM_F_EXCL };
    Netlink::open()?.qdisc_new(
        index,
        parse_handle(parent)?,
        parse_handle(handle)?,
        attributes,
        flags,
    )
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

/// Sent bytes per class, keyed like `tc -s class show` (`7a:1`).
pub(crate) fn class_bytes(dev: &str) -> Result<BTreeMap<String, u64>, String> {
    let index = ifindex(dev)?;
    let mut nl = Netlink::open()?;
    let mut out = BTreeMap::new();
    for c in nl.class_dump(index)? {
        let bytes = c.attributes.iter().find_map(|a| match a {
            TcAttribute::Stats2(list) => list.iter().find_map(|s| match s {
                TcStats2::Basic(b) => Some(b.bytes),
                _ => None,
            }),
            _ => None,
        });
        if let Some(bytes) = bytes {
            let h = c.header.handle;
            out.insert(format!("{:x}:{:x}", h.major, h.minor), bytes);
        }
    }
    Ok(out)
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

    #[test]
    fn tbf_rate_is_read_back_from_encoded_options() {
        let mut payload = Vec::new();
        for o in tbf_options(8000) {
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
            DefaultNla::new(TCA_OPTIONS, payload),
        )])];
        assert_eq!(tbf_rate(&attributes), Some(1_000_000));
    }

    #[test]
    fn rates_above_32_bits_use_rate64() {
        assert_eq!(tbf_options(40_000_000).len(), 2);
        assert_eq!(tbf_options(8).len(), 1);
    }

    // Needs CAP_NET_ADMIN: run with `unshare -Urn cargo test -p qosnetworkmanager -- --ignored`.
    #[test]
    #[ignore]
    fn kernel_accepts_prio_and_tbf_and_reports_them_back() {
        let dev = "lo";
        prio_root(dev, 0x7a, false).unwrap();
        assert!(has_prio_root(dev, 0x7a).unwrap());
        assert!(!has_foreign_root(dev).map(|f| !f).unwrap());
        tbf_leaf(dev, "7a:1", "100:", 8000, false).unwrap();
        tbf_leaf(dev, "7a:1", "100:", 16000, true).unwrap();
        let q = qdisc_json(dev).unwrap();
        let leaf = q.iter().find(|q| q["parent"] == "7a:1").unwrap();
        assert_eq!(leaf["kind"], "tbf");
        assert_eq!(leaf["options"]["rate"], 2_000_000);
        assert!(class_bytes(dev).unwrap().contains_key("7a:1"));
        del_qdisc(dev, "7a:1", "100:").unwrap();
        del_qdisc(dev, "root", "7a:").unwrap();
        assert!(!has_prio_root(dev, 0x7a).unwrap());
    }
}
