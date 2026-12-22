/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Loads the tc eBPF classifiers (see `ebpf/src/main.rs`) and keeps their Model-WAN-IP -> class maps equal to
//! the approved registrations. Replaces `tc filter` (Downlink) and iptables CLASSIFY (Uplink).
//!
//! Attach prefers TCX and falls back to a clsact `cls_bpf` filter when the kernel (or a vendor backport)
//! rejects it, so no kernel version string is parsed. If the object was not built, BPF is not permitted, or
//! `PULLPIRI_QOS_CLASSIFIER=cli` is set, every entry point returns `Ok(false)` and the caller keeps using the
//! CLI classifiers.
use crate::{Direction, ModelRegistration};
use aya::maps::HashMap as BpfHashMap;
use aya::programs::tc::{
    qdisc_add_clsact, NlOptions, SchedClassifier, SchedClassifierLinkId, TcAttachOptions,
    TcAttachType,
};
use aya::programs::LinkOrder;
use aya::Ebpf;
use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::sync::Mutex;

#[cfg(qos_ebpf)]
static OBJECT: &[u8] = aya::include_bytes_aligned!(concat!(env!("OUT_DIR"), "/qos_classifier"));
#[cfg(not(qos_ebpf))]
static OBJECT: &[u8] = &[];

struct Attached {
    program: &'static str,
    device: String,
    link: SchedClassifierLinkId,
}

struct State {
    ebpf: Ebpf,
    attached: Vec<Attached>,
    mode: &'static str,
}

enum Loaded {
    Untried,
    Unavailable,
    Ready(Box<State>),
}

static STATE: Mutex<Loaded> = Mutex::new(Loaded::Untried);

/// Map content for the registrations: key = IPv4 as stored in the packet, value = class minor (slot + 1).
pub(crate) fn desired(entries: &[(Ipv4Addr, usize)]) -> BTreeMap<u32, u32> {
    entries
        .iter()
        .map(|(ip, slot)| (u32::from_ne_bytes(ip.octets()), 1 + *slot as u32))
        .collect()
}

/// Keys to delete and entries to write so `current` becomes `wanted`; unchanged entries are not touched.
pub(crate) fn diff(
    current: &BTreeMap<u32, u32>,
    wanted: &BTreeMap<u32, u32>,
) -> (Vec<u32>, Vec<(u32, u32)>) {
    let stale = current
        .keys()
        .filter(|k| !wanted.contains_key(k))
        .copied()
        .collect();
    let changed = wanted
        .iter()
        .filter(|(k, v)| current.get(k) != Some(v))
        .map(|(k, v)| (*k, *v))
        .collect();
    (stale, changed)
}

fn load() -> Loaded {
    if std::env::var("PULLPIRI_QOS_CLASSIFIER").as_deref() == Ok("cli") || OBJECT.is_empty() {
        return Loaded::Unavailable;
    }
    let mut ebpf = match Ebpf::load(OBJECT) {
        Ok(e) => e,
        Err(e) => {
            println!("QoS eBPF classifier unavailable, using tc/iptables: {e}");
            return Loaded::Unavailable;
        }
    };
    for name in ["downlink_egress", "uplink_ingress", "uplink_egress"] {
        let loaded = ebpf
            .program_mut(name)
            .ok_or_else(|| format!("missing program {name}"))
            .and_then(|p| {
                let p: &mut SchedClassifier = p.try_into().map_err(|e| format!("{e}"))?;
                p.load().map_err(|e| format!("{e}"))
            });
        if let Err(e) = loaded {
            println!("QoS eBPF classifier unavailable, using tc/iptables: {name}: {e}");
            return Loaded::Unavailable;
        }
    }
    Loaded::Ready(Box::new(State {
        ebpf,
        attached: Vec::new(),
        mode: "tcx",
    }))
}

impl State {
    fn sync_map(&mut self, map: &str, wanted: &BTreeMap<u32, u32>) -> Result<(), String> {
        let m = self.ebpf.map_mut(map).ok_or("missing eBPF map")?;
        let mut m: BpfHashMap<_, u32, u32> = BpfHashMap::try_from(m).map_err(|e| e.to_string())?;
        let current: BTreeMap<u32, u32> = m
            .iter()
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        let (stale, changed) = diff(&current, wanted);
        for key in stale {
            m.remove(&key).map_err(|e| e.to_string())?;
        }
        for (key, value) in changed {
            m.insert(key, value, 0).map_err(|e| e.to_string())?;
        }
        // Read back: the kernel map must equal the approved mapping.
        let after: BTreeMap<u32, u32> = m
            .iter()
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        if &after != wanted {
            return Err(
                "eBPF classifier map differs from approved Model WAN IP/class mapping".into(),
            );
        }
        Ok(())
    }

    fn program(&mut self, name: &str) -> Result<&mut SchedClassifier, String> {
        self.ebpf
            .program_mut(name)
            .ok_or("missing eBPF program")?
            .try_into()
            .map_err(|e: aya::programs::ProgramError| e.to_string())
    }

    fn attach(
        &mut self,
        program: &'static str,
        device: &str,
        kind: TcAttachType,
    ) -> Result<(), String> {
        if self
            .attached
            .iter()
            .any(|a| a.program == program && a.device == device)
        {
            return Ok(());
        }
        let prog = self.program(program)?;
        let tcx = TcAttachOptions::TcxOrder(LinkOrder::default());
        let (link, mode) = match prog.attach_with_options(device, kind, tcx) {
            Ok(link) => (link, "tcx"),
            Err(_) => {
                // No TCX support: classic clsact + cls_bpf (direct-action).
                let _ = qdisc_add_clsact(device);
                let nl = TcAttachOptions::Netlink(NlOptions::default());
                let link = prog
                    .attach_with_options(device, kind, nl)
                    .map_err(|e| format!("attach {program} to {device}: {e}"))?;
                (link, "cls_bpf")
            }
        };
        self.mode = mode;
        self.attached.push(Attached {
            program,
            device: device.to_string(),
            link,
        });
        Ok(())
    }

    // Detach this lane's programs from every device except those in `keep`.
    fn detach_except(&mut self, programs: &[&str], keep: &[(&str, String)]) -> Result<(), String> {
        let mut index = 0;
        while index < self.attached.len() {
            let a = &self.attached[index];
            let stay = !programs.contains(&a.program)
                || keep.iter().any(|(p, d)| *p == a.program && *d == a.device);
            if stay {
                index += 1;
                continue;
            }
            let a = self.attached.remove(index);
            self.program(a.program)?
                .detach(a.link)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

type Hook = (&'static str, String, TcAttachType);

// Map and hooks of one lane. Downlink shapes the WAN bridge egress; Uplink marks on the bridge ingress
// (before the modem SNAT) and sets the HTB class on the modem egress.
fn lane(r: &ModelRegistration) -> (&'static str, Vec<Hook>) {
    match r.direction {
        Direction::Downlink => (
            "DOWNLINK_SLOTS",
            vec![("downlink_egress", r.bridge.clone(), TcAttachType::Egress)],
        ),
        Direction::Uplink => (
            "UPLINK_SLOTS",
            vec![
                ("uplink_ingress", r.bridge.clone(), TcAttachType::Ingress),
                (
                    "uplink_egress",
                    r.network.wan_if.clone(),
                    TcAttachType::Egress,
                ),
            ],
        ),
    }
}

fn with_state<T>(f: impl FnOnce(&mut State) -> Result<T, String>) -> Result<Option<T>, String> {
    let mut guard = STATE.lock().map_err(|_| "eBPF state poisoned")?;
    if matches!(*guard, Loaded::Untried) {
        *guard = load();
    }
    match &mut *guard {
        Loaded::Ready(state) => f(state).map(Some),
        _ => Ok(None),
    }
}

/// Make the kernel classifier equal to `entries` (Model WAN IP, slot). `Ok(false)`: eBPF is not in use.
pub(crate) fn sync(r: &ModelRegistration, entries: &[(Ipv4Addr, usize)]) -> Result<bool, String> {
    let (map, hooks) = lane(r);
    let wanted = desired(entries);
    Ok(with_state(|s| {
        s.sync_map(map, &wanted)?;
        let keep: Vec<(&str, String)> = hooks.iter().map(|(p, d, _)| (*p, d.clone())).collect();
        let programs: Vec<&str> = hooks.iter().map(|(p, _, _)| *p).collect();
        for (program, device, kind) in &hooks {
            s.attach(program, device, *kind)?;
        }
        s.detach_except(&programs, &keep)
    })?
    .is_some())
}

/// Remove the lane's classifier (last Model removed). `Ok(false)`: eBPF is not in use.
pub(crate) fn release(r: &ModelRegistration) -> Result<bool, String> {
    let (map, hooks) = lane(r);
    let programs: Vec<&str> = hooks.iter().map(|(p, _, _)| *p).collect();
    Ok(with_state(|s| {
        s.detach_except(&programs, &[])?;
        s.sync_map(map, &BTreeMap::new())
    })?
    .is_some())
}

/// Attach mode actually used (`tcx` or `cls_bpf`), for the policy snapshot.
pub(crate) fn mode() -> &'static str {
    match STATE.lock().as_deref() {
        Ok(Loaded::Ready(s)) => s.mode,
        _ => "none",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_packet_order_and_values_are_slot_plus_one() {
        let map = desired(&[
            (Ipv4Addr::new(10, 1, 2, 3), 0),
            (Ipv4Addr::new(10, 1, 2, 4), 4),
        ]);
        assert_eq!(map[&u32::from_ne_bytes([10, 1, 2, 3])], 1);
        assert_eq!(map[&u32::from_ne_bytes([10, 1, 2, 4])], 5);
    }

    #[test]
    fn only_changed_entries_are_written() {
        let current = BTreeMap::from([(1, 1), (2, 2), (3, 3)]);
        let wanted = BTreeMap::from([(2, 2), (3, 9), (4, 4)]);
        let (stale, changed) = diff(&current, &wanted);
        assert_eq!(stale, vec![1]);
        assert_eq!(changed, vec![(3, 9), (4, 4)]);
        assert_eq!(diff(&wanted, &wanted), (vec![], vec![]));
    }

    // Needs CAP_BPF + CAP_NET_ADMIN: run as root inside a throw-away netns (see the QoS README).
    #[test]
    #[ignore]
    fn kernel_loads_attaches_and_syncs_maps() {
        let Loaded::Ready(mut s) = load() else {
            panic!("eBPF classifiers could not be loaded");
        };
        s.attach("downlink_egress", "lo", TcAttachType::Egress)
            .unwrap();
        s.attach("uplink_ingress", "lo", TcAttachType::Ingress)
            .unwrap();
        s.attach("uplink_egress", "lo", TcAttachType::Egress)
            .unwrap();
        let wanted = desired(&[
            (Ipv4Addr::new(10, 0, 0, 2), 0),
            (Ipv4Addr::new(10, 0, 0, 3), 2),
        ]);
        s.sync_map("DOWNLINK_SLOTS", &wanted).unwrap();
        s.sync_map("UPLINK_SLOTS", &wanted).unwrap();
        s.sync_map("DOWNLINK_SLOTS", &BTreeMap::new()).unwrap();
        s.detach_except(&["downlink_egress", "uplink_ingress", "uplink_egress"], &[])
            .unwrap();
        assert!(s.attached.is_empty());
    }

    // Sends real packets through lo: the Model IP must land in its own HTB class, others in the default band.
    #[test]
    #[ignore]
    fn kernel_classifies_packets_into_the_model_band() {
        use crate::netlink::{class_bytes, htb_tree};
        let Loaded::Ready(mut s) = load() else {
            panic!("eBPF classifiers could not be loaded");
        };
        htb_tree("lo", 0x7a, &[1, 3, 0x10], 800_000).unwrap();
        s.attach("downlink_egress", "lo", TcAttachType::Egress)
            .unwrap();
        let wanted = desired(&[(Ipv4Addr::new(127, 0, 0, 2), 2)]);
        s.sync_map("DOWNLINK_SLOTS", &wanted).unwrap();
        let before = class_bytes("lo").unwrap();
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        for _ in 0..50 {
            socket.send_to(&[0u8; 200], "127.0.0.2:9").unwrap();
        }
        for _ in 0..20 {
            socket.send_to(&[0u8; 200], "127.0.0.3:9").unwrap();
        }
        let after = class_bytes("lo").unwrap();
        let grown = |c: &str| after[c] - before.get(c).copied().unwrap_or(0);
        assert!(
            grown("7a:3") >= 50 * 200,
            "model band got {}",
            grown("7a:3")
        );
        assert!(
            grown("7a:10") >= 20 * 200,
            "default band got {}",
            grown("7a:10")
        );
        assert_eq!(grown("7a:1"), 0);
        s.detach_except(&["downlink_egress"], &[]).unwrap();
        crate::netlink::del_qdisc("lo", "root", "7a:").unwrap();
    }

    fn sh(script: &str) {
        let out = std::process::Command::new("sh")
            .args(["-ec", script])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{script}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Uplink path end to end: container -> bridge ingress (mark) -> forward + SNAT -> modem egress (band).
    #[test]
    #[ignore]
    fn kernel_classifies_forwarded_uplink_packets_behind_snat() {
        use crate::netlink::{class_bytes, htb_tree};
        // Named netns live in the shared /run/netns, so remove leftovers before and after the test.
        struct Cleanup;
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::process::Command::new("sh")
                    .args(["-c", "ip netns del ct; ip netns del net; while iptables -D FORWARD -i br0 -o wan0 -j ACCEPT -m comment --comment pullpiri-qos-test; do :; done; while iptables -D FORWARD -i wan0 -o br0 -j ACCEPT -m comment --comment pullpiri-qos-test; do :; done"])
                    .output();
            }
        }
        let _cleanup = Cleanup;
        drop(
            std::process::Command::new("sh")
                .args(["-c", "ip netns del ct; ip netns del net; while iptables -D FORWARD -i br0 -o wan0 -j ACCEPT -m comment --comment pullpiri-qos-test; do :; done; while iptables -D FORWARD -i wan0 -o br0 -j ACCEPT -m comment --comment pullpiri-qos-test; do :; done"])
                .output(),
        );
        sh("ip netns add ct; ip netns add net
            ip link add ct0 type veth peer name br0; ip link set ct0 netns ct
            ip link add wan0 type veth peer name wan1; ip link set wan1 netns net
            ip netns exec ct sh -c 'ip link set lo up; ip addr add 10.9.0.2/24 dev ct0; ip addr add 10.9.0.3/24 dev ct0; ip link set ct0 up; ip route add default via 10.9.0.1'
            ip addr add 10.9.0.1/24 dev br0; ip link set br0 up
            ip addr add 192.168.50.1/24 dev wan0; ip link set wan0 up
            ip netns exec net sh -c 'ip link set lo up; ip addr add 192.168.50.2/24 dev wan1; ip link set wan1 up'
            echo 1 > /proc/sys/net/ipv4/ip_forward
            for f in all default br0 wan0; do echo 0 > /proc/sys/net/ipv4/conf/$f/rp_filter; done
            iptables -t nat -A POSTROUTING -o wan0 -j MASQUERADE
            iptables -I FORWARD 1 -i br0 -o wan0 -j ACCEPT -m comment --comment pullpiri-qos-test
            iptables -I FORWARD 1 -i wan0 -o br0 -j ACCEPT -m comment --comment pullpiri-qos-test");
        let Loaded::Ready(mut s) = load() else {
            panic!("eBPF classifiers could not be loaded");
        };
        htb_tree("wan0", 0x7b, &[1, 3, 0x10], 800_000).unwrap();
        s.attach("uplink_ingress", "br0", TcAttachType::Ingress)
            .unwrap();
        s.attach("uplink_egress", "wan0", TcAttachType::Egress)
            .unwrap();
        s.sync_map("UPLINK_SLOTS", &desired(&[(Ipv4Addr::new(10, 9, 0, 2), 2)]))
            .unwrap();
        println!("attach mode: {}", s.mode);
        let before = class_bytes("wan0").unwrap();
        let send = |src: &str, count: u32| {
            sh(&format!(
                "ip netns exec ct python3 -c \"import socket;s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM);s.bind(('{src}',0))\nfor _ in range({count}): s.sendto(b'x'*200,('192.168.50.2',9))\""
            ))
        };
        send("10.9.0.2", 40);
        send("10.9.0.3", 15);
        let after = class_bytes("wan0").unwrap();
        let grown = |c: &str| after[c] - before.get(c).copied().unwrap_or(0);
        assert!(
            grown("7b:3") >= 40 * 200,
            "model band got {}",
            grown("7b:3")
        );
        assert!(
            grown("7b:10") >= 15 * 200,
            "default band got {}",
            grown("7b:10")
        );
        assert_eq!(grown("7b:1"), 0);
    }
}
