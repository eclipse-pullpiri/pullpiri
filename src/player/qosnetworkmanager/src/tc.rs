/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Kernel side of the QoS Manager: PRIO/TBF queues and WAN-IP classifiers on the host WAN bridge.
use crate::allocation::{allocate, BandwidthRequest, PACKET_OVERHEAD_ALLOWANCE};
use crate::observation::{reconcile_with_feedback, DeliveryFeedback, ObservationBatch};
use crate::ModelRegistration;
use common::spec::artifact::network::qos::types::{Direction, QosLevel};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::process::Command;
use std::time::Instant;

// Run tc on the host WAN bridge only for registrations targeting this node.
pub(crate) fn authorize(r: &ModelRegistration) -> Result<(), String> {
    r.validate()?;
    let node = std::env::var("PULLPIRI_QOS_NODE").map_err(|_| "Missing QoS node identity")?;
    if r.node != node {
        return Err("Registration targets a different HPC".into());
    }
    Ok(())
}
// Filters still use the tc CLI until the eBPF classifier replaces them.
pub(crate) fn tc(r: &ModelRegistration, args: &[String]) -> Result<String, String> {
    authorize(r)?;
    let output = Command::new("tc")
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().into());
    }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}
// Apply the same authorization checks to internally generated commands.
pub(crate) fn command(r: &ModelRegistration, text: &str) -> Result<String, String> {
    tc(
        r,
        &text
            .split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>(),
    )
}
/// Deadline Models are the only ones that depend on application observations.
pub(crate) fn has_deadline(registrations: &BTreeMap<String, ModelRegistration>) -> bool {
    registrations
        .values()
        .any(|r| r.qos.level == QosLevel::Deadline)
}
pub(crate) fn level_rank(level: QosLevel) -> usize {
    match level {
        QosLevel::Emergency => 0,
        QosLevel::Realtime => 1,
        QosLevel::Deadline => 2,
        QosLevel::BestEffort => 3,
    }
}
// PRIO serves lower bands first: place higher QoS levels in earlier bands, keeping registration order within a level.
pub(crate) fn level_slots(
    registrations: &BTreeMap<String, ModelRegistration>,
    previous: &BTreeMap<String, usize>,
) -> Result<BTreeMap<String, usize>, String> {
    if registrations.len() > 15 {
        return Err("No free Model slot".into());
    }
    let mut ids: Vec<_> = registrations.keys().cloned().collect();
    ids.sort_by_key(|id| {
        (
            level_rank(registrations[id].qos.level),
            previous.get(id).copied().unwrap_or(usize::MAX),
        )
    });
    Ok(ids
        .into_iter()
        .enumerate()
        .map(|(slot, id)| (id, slot))
        .collect())
}
// Cap reported demand by the approved target without guessing unknown demand.
pub(crate) fn requests(
    registrations: &BTreeMap<String, ModelRegistration>,
) -> Vec<BandwidthRequest> {
    registrations
        .values()
        .map(|r| BandwidthRequest {
            model: r.model_id.clone(),
            qos: Some(r.qos.clone()),
            active: true,
            demand_mbps: r.qos.target_bandwidth_mbps.map(f64::from),
        })
        .collect()
}
// Budget = the link capacity reported over the last second (CurrentBudgetMbps).
// Observations older than 10 s are treated as out of service and rejected.
pub(crate) fn capacity_budget(r: &ModelRegistration) -> Result<u32, String> {
    let path = std::env::var("PULLPIRI_QOS_CAPACITY_FILE").map_err(|_| {
        "PULLPIRI_QOS_CAPACITY_FILE is required: link capacity is observed, not declared"
    })?;
    let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let value: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    // Each direction reads its own capacity observation.
    let key = match r.direction {
        Direction::Downlink => "downlinkCapacityMbps",
        Direction::Uplink => "uplinkCapacityMbps",
    };
    // No cross-direction fallback: an Uplink budget must never be derived from the Downlink observation.
    let capacity = value[key]
        .as_u64()
        .filter(|v| *v <= 10000)
        .ok_or_else(|| format!("Missing or invalid {key}"))?;
    let observed = value["observedUnixMs"]
        .as_u64()
        .ok_or("Missing capacity timestamp")?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis() as u64;
    if observed > now + 1000 || now.saturating_sub(observed) > 10000 {
        return Err("Stale capacity observation".into());
    }
    // Leave link-disconnection handling to the capacity provider and use a positive kernel budget.
    Ok((capacity as u32).max(1))
}
// Share of the budget kept for traffic without a registration (Uplink only; Downlink leftovers already remain).
pub(crate) fn unclassified_reserve(direction: Direction, budget: u32) -> u32 {
    if direction == Direction::Uplink && budget > 1 {
        (budget / 20).max(1)
    } else {
        0
    }
}
// Use independent PRIO/TBF leaves to avoid cross-flow token blocking.
// Represent zero allocation as 1,000 bytes/s without changing TCP windows.
pub(crate) fn tbf_rates(allocations: &[f64], budget: u32) -> Result<Vec<u64>, String> {
    let mut rates: Vec<u64> = allocations
        .iter()
        .map(|a| ((*a * 1000.0).floor() as u64).max(8))
        .collect();
    let available = u64::from(budget) * 1000;
    let mut excess = (rates.iter().sum::<u64>() + 1).saturating_sub(available);
    for rate in rates.iter_mut().rev() {
        let reduction = excess.min(rate.saturating_sub(8));
        *rate -= reduction;
        excess -= reduction;
    }
    if excess != 0 {
        return Err("Budget cannot accommodate the per-flow 1KB/s floors".into());
    }
    // Use only idle approved capacity for packet overhead; never inflate a saturated budget.
    let spare = available.saturating_sub(rates.iter().sum::<u64>() + 1);
    let wanted: Vec<u64> = allocations
        .iter()
        .map(|a| (*a * 1000.0 * PACKET_OVERHEAD_ALLOWANCE).floor() as u64)
        .collect();
    let total: u64 = wanted.iter().sum();
    let grant = spare.min(total);
    if total > 0 {
        for (rate, overhead) in rates.iter_mut().zip(wanted) {
            *rate += (u128::from(grant) * u128::from(overhead) / u128::from(total)) as u64;
        }
    }
    Ok(rates)
}

pub(crate) fn verify_tbf(qdisc: &Value, rate_kbit: u64) -> Result<(), String> {
    let rate = qdisc["options"]["rate"]
        .as_u64()
        .or_else(|| qdisc["rate"].as_u64());
    if qdisc["kind"] != "tbf" || rate != Some(rate_kbit * 125) {
        return Err("Kernel TBF rate differs from planned settings".into());
    }
    Ok(())
}

pub(crate) fn apply_tbf(
    r: &ModelRegistration,
    class: &str,
    handle: &str,
    rate: u64,
    existing: &[Value],
) -> Result<(), String> {
    let found = existing
        .iter()
        .find(|q| q["parent"] == class && q["handle"] == handle);
    if found.is_some_and(|q| verify_tbf(q, rate).is_ok()) {
        return Ok(());
    }
    if found.is_some_and(|q| q["kind"] != "tbf") {
        return Err("Non-owned leaf queue".into());
    }
    authorize(r)?;
    crate::netlink::tbf_leaf(r.device(), class, handle, rate, found.is_some())
}
// Preserve valid classifiers across capacity-only updates. `ips[slot]` is the Model WAN IP (0 = free slot).
pub(crate) fn classifier_commands(device: &str, existing: &str, ips: &[u32]) -> Vec<String> {
    if verify_classifiers(existing, ips).is_ok() {
        return Vec::new();
    }
    let mut commands = Vec::new();
    // Change only affected slots so healthy packets never fall into the default queue.
    for index in 0..15 {
        let priority = 10 + index;
        let mut section = String::new();
        let mut selected = false;
        for line in existing.lines() {
            let words: Vec<_> = line.split_whitespace().collect();
            if words.first() == Some(&"filter") {
                selected = words
                    .windows(2)
                    .any(|p| p[0] == "pref" && p[1] == priority.to_string());
            }
            if selected {
                section.push_str(line);
                section.push('\n');
            }
        }
        let ip = ips.get(index).copied().unwrap_or(0);
        let mut expected = vec![0; index + 1];
        expected[index] = ip;
        if verify_classifiers(&section, &expected).is_ok() {
            continue;
        }
        if !section.is_empty() {
            commands.push(format!(
                "filter del dev {device} protocol ip parent 7a: pref {priority}"
            ));
        }
        if ip != 0 {
            commands.push(format!("filter add dev {device} protocol ip parent 7a: pref {priority} u32 match ip dst {}/32 flowid 7a:{:x}", Ipv4Addr::from(ip), 1+index));
        }
    }
    commands
}
// Verify WAN-IP-to-class mappings and reject unexpected drop actions.
pub(crate) fn verify_classifiers(text: &str, ips: &[u32]) -> Result<(), String> {
    let mut observed = Vec::new();
    let mut class = None;
    let mut drops = Vec::new();
    let mut ip = None;
    for line in text.lines() {
        let words: Vec<_> = line.split_whitespace().collect();
        if let Some(index) = words
            .iter()
            .position(|word| word.trim_start_matches('*') == "flowid")
        {
            class = words.get(index + 1).map(|value| value.to_string());
        }
        if words.first() == Some(&"match")
            && words.get(2) == Some(&"at")
            && words.get(3) == Some(&"16")
        {
            let target = class.take().unwrap_or_default();
            if target != "7a:10" {
                observed.push((target, words[1].to_string()));
            }
            ip = words[1]
                .split('/')
                .next()
                .and_then(|value| u32::from_str_radix(value, 16).ok());
        }
        if words.contains(&"drop") {
            if let Some(ip) = ip {
                drops.push(ip);
            }
        }
    }
    let expected: Vec<_> = ips
        .iter()
        .enumerate()
        .filter(|(_, ip)| **ip != 0)
        .map(|(index, ip)| (format!("7a:{:x}", 1 + index), format!("{ip:08x}/ffffffff")))
        .collect();
    if observed != expected {
        return Err("Kernel classifiers differ from approved Model WAN IP/class mapping".into());
    }
    if !drops.is_empty() {
        return Err("Unexpected packet-drop rule in WAN classifiers".into());
    }
    Ok(())
}
// Log each kernel apply as one line (read by the simulator trace view from the container log).
pub(crate) fn apply(
    registrations: &BTreeMap<String, ModelRegistration>,
    observation: Option<&(ObservationBatch, Instant)>,
    slots: &BTreeMap<String, usize>,
    feedback: &BTreeMap<String, DeliveryFeedback>,
    budget_override: Option<u32>,
) -> Result<Value, String> {
    let result = apply_inner(registrations, observation, slots, feedback, budget_override);
    if !registrations.is_empty() {
        match &result {
            Ok(_) => println!(
                "QoS ApplyNetworkClasses ok: {} model(s)",
                registrations.len()
            ),
            Err(e) => println!("QoS ApplyNetworkClasses failed: {e}"),
        }
    }
    result
}
// Require both queue settings and classifier readback to match the approved scope.
// Recompute Deadline demand from current observations and capacity, not old acceleration.
fn apply_inner(
    registrations: &BTreeMap<String, ModelRegistration>,
    observation: Option<&(ObservationBatch, Instant)>,
    slots: &BTreeMap<String, usize>,
    feedback: &BTreeMap<String, DeliveryFeedback>,
    budget_override: Option<u32>,
) -> Result<Value, String> {
    let Some(first) = registrations.values().next() else {
        return Ok(json!({"allocations":[]}));
    };
    if registrations.values().any(|r| r.network != first.network) {
        return Err("This node service currently accepts one manager network scope".into());
    }
    // Limit registrations until multi-interface ownership is supported.
    if registrations.len() > 15 {
        return Err("QoS network scope supports at most 15 flows".into());
    }
    let mut addresses = std::collections::BTreeSet::new();
    for r in registrations.values() {
        r.validate()?;
        if !addresses.insert(r.ip) {
            return Err("Overlapping Model WAN IP classifiers".into());
        }
    }
    let mut used_slots = std::collections::BTreeSet::new();
    for id in registrations.keys() {
        let slot = slots.get(id).ok_or("Missing stable Model slot")?;
        if *slot >= 15 || !used_slots.insert(*slot) {
            return Err("Invalid or duplicate Model slot".into());
        }
    }
    let (d, h) = (first.device(), first.handle());
    let budget = match budget_override {
        Some(b) => b,
        None => capacity_budget(first)?,
    }; // Validate Deadline rates and allocations before changing the kernel.
       // Uplink keeps a floor for unclassified traffic (host DNS/NTP, TCP ACKs of Downlink flows) so it cannot starve.
    let reserve = unclassified_reserve(first.direction, budget);
    let alloc = budget - reserve;
    let mut input = requests(registrations);
    let mut details = BTreeMap::new();
    if let Some((batch, at)) = observation {
        if has_deadline(registrations) && !batch.paused && at.elapsed().as_secs_f64() > 5.0 {
            return Err("Application observation expired; last verified settings retained".into());
        }
        details = reconcile_with_feedback(
            alloc,
            &mut input,
            batch,
            at.elapsed().as_secs_f64(),
            feedback,
        )?;
    }
    let plan = allocate(alloc, &input)?;
    authorize(first)?;
    let major = u16::from_str_radix(h, 16).map_err(|e| e.to_string())?;
    if !crate::netlink::has_prio_root(d, major)? {
        let foreign = crate::netlink::has_foreign_root(d)?;
        // A real modem interface usually has a default root queue; replacing it is an explicit operator opt-in.
        if foreign && std::env::var("PULLPIRI_QOS_REPLACE_ROOT_QDISC").as_deref() != Ok("true") {
            return Err("Non-owned egress queue exists; set PULLPIRI_QOS_REPLACE_ROOT_QDISC=true to replace it".into());
        }
        crate::netlink::prio_root(d, major, foreign)?;
    }
    let before: Vec<Value> = crate::netlink::qdisc_json(d)?;
    let rates = tbf_rates(
        &plan
            .allocations
            .iter()
            .map(|a| a.allocated_mbps)
            .collect::<Vec<_>>(),
        alloc,
    )?;
    // Traffic without QoS registration uses capacity left after QoS flows instead of being blocked.
    let unclassified = (u64::from(budget) * 1000)
        .saturating_sub(rates.iter().sum::<u64>())
        .max(1);
    apply_tbf(first, &format!("{h}:10"), "999:", unclassified, &before)?;
    let mut allocations = Vec::new();
    for (position, (r, a)) in registrations.values().zip(&plan.allocations).enumerate() {
        let index = slots[&r.model_id];
        let class = format!("{h}:{:x}", 1 + index);
        let handle = format!("{:x}:", 0x100 + index);
        apply_tbf(first, &class, &handle, rates[position], &before)?;
        let priority = level_rank(r.qos.level);
        allocations.push(json!({"model":r.model_id,"level":r.qos.level,"minBandwidthMbps":r.qos.min_bandwidth_mbps,
            "wanIp":r.ip.to_string(),"demandMbps":a.demand_mbps,"demandKnown":a.demand_mbps.is_some(),
            "classId":class,"allocatedMbps":a.allocated_mbps,"kernelRateMbps":rates[position] as f64/1000.0,
            "overheadAllowanceMbps":(rates[position] as f64/1000.0-a.allocated_mbps).max(0.0),
            "unmetMinimumMbps":a.unmet_minimum_mbps,"priorityRank":priority}));
    }
    for allocation in &allocations {
        if let Some(detail) = details.get_mut(allocation["model"].as_str().unwrap_or_default()) {
            detail.at_risk = !detail.complete
                && (detail.seconds_left <= 0.0
                    || allocation["allocatedMbps"].as_f64().unwrap_or(0.0)
                        * detail.delivery_efficiency
                        + 0.001
                        < detail.required_mbps);
        }
    }
    // Model WAN IP -> slot, shared by the eBPF maps and the CLI fallback.
    let entries: Vec<(Ipv4Addr, usize)> = registrations
        .values()
        .map(|r| (r.ip, slots[&r.model_id]))
        .collect();
    // Prefer the eBPF classifier; without it (not built, no BPF permission, PULLPIRI_QOS_CLASSIFIER=cli)
    // keep the tc filter / iptables classifiers.
    let ebpf = crate::bpf::sync(first, &entries)?;
    if !ebpf && first.direction == Direction::Uplink {
        // Unregistered uplink traffic falls to the default band through the priomap.
        uplink_classifiers(first, &entries)?;
    } else if !ebpf {
        let mut ips = vec![0u32; 15];
        for r in registrations.values() {
            ips[slots[&r.model_id]] = u32::from(r.ip);
        }
        let existing_filters = command(first, &format!("filter show dev {d} parent 7a:"))?;
        for args in classifier_commands(d, &existing_filters, &ips) {
            command(first, &args)?;
        }
        if !existing_filters.contains("pref 100") {
            command(
                first,
                &format!(
                    "filter add dev {d} protocol all parent 7a: pref 100 matchall classid 7a:10"
                ),
            )?;
        }
        verify_classifiers(
            &command(first, &format!("filter show dev {d} parent 7a:"))?,
            &ips,
        )?;
    }
    let queues: Vec<Value> = crate::netlink::qdisc_json(d)?;
    for (a, rate) in allocations.iter().zip(&rates) {
        let leaf = queues
            .iter()
            .find(|q| q["parent"] == a["classId"])
            .ok_or("Missing TBF leaf")?;
        verify_tbf(leaf, *rate)?;
    }
    let default_leaf = queues
        .iter()
        .find(|q| q["parent"] == format!("{h}:10"))
        .ok_or("Missing unclassified TBF leaf")?;
    verify_tbf(default_leaf, unclassified)?;
    // Expose verified settings separately from actual transmission success.
    Ok(
        json!({"budgetMbps":budget,"degraded":plan.degraded,"allocations":allocations,"verified":true,"unclassifiedMbps":unclassified as f64/1000.0,"reservedUnclassifiedMbps":reserve,
        "deadlineDetails":details,"settingsVerified":true,
        "scheduler":"prio-tbf","classifiersVerified":true,"capacitySource":"wan-network-budget-capped-by-observed-capacity","classifier":if ebpf {"ebpf-model-wan-ip"} else if first.direction==Direction::Uplink {"model-wan-ip-source-classify"} else {"model-wan-ip"},"classifierAttach":if ebpf {crate::bpf::mode()} else {"cli"},"direction":first.direction}),
    )
}

// Uplink: source NAT on the modem hides the Model IP from tc filters there, so packets are
// classified before NAT (mangle POSTROUTING) with CLASSIFY into the PRIO band.
const UPLINK_RULE: &str = "pullpiri-qos-uplink";
fn iptables(r: &ModelRegistration, args: &[String]) -> Result<String, String> {
    r.validate()?;
    let node = std::env::var("PULLPIRI_QOS_NODE").map_err(|_| "Missing QoS node identity")?;
    if r.node != node {
        return Err("Registration targets a different HPC".into());
    }
    let output = Command::new("iptables")
        .args(args)
        .output()
        .map_err(|e| format!("iptables: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().into());
    }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}
// Parse owned CLASSIFY rules (`iptables -S` lines with the owner comment) into (source IP, class).
pub(crate) fn uplink_rules(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter(|l| l.starts_with("-A POSTROUTING") && l.contains(UPLINK_RULE))
        .filter_map(|l| {
            let w: Vec<_> = l.split_whitespace().collect();
            let at = |k: &str| {
                w.iter()
                    .position(|x| *x == k)
                    .and_then(|i| w.get(i + 1))
                    .map(|v| v.to_string())
            };
            // iptables prints classes zero-padded (007b:0001); normalize to tc form (7b:1).
            let class = at("--set-class")?;
            let (major, minor) = class.split_once(':')?;
            let hex = |v: &str| u32::from_str_radix(v, 16).ok().map(|n| format!("{n:x}"));
            Some((
                at("-s")?.trim_end_matches("/32").to_string(),
                format!("{}:{}", hex(major)?, hex(minor)?),
            ))
        })
        .collect()
}
// Make owned CLASSIFY rules equal to `entries` (Model WAN IP, slot); other rules are never touched.
pub(crate) fn uplink_classifiers(
    r: &ModelRegistration,
    entries: &[(Ipv4Addr, usize)],
) -> Result<(), String> {
    let (d, h) = (r.device().to_string(), r.handle());
    let list = || iptables(r, &["-t", "mangle", "-S", "POSTROUTING"].map(String::from));
    let mut wanted: Vec<(String, String)> = entries
        .iter()
        .map(|(ip, slot)| (ip.to_string(), format!("{h}:{:x}", 1 + slot)))
        .collect();
    wanted.sort();
    let mut current = uplink_rules(&list()?);
    current.sort();
    if current == wanted {
        return Ok(());
    }
    let rule = |op: &str, ip: &str, class: &str| {
        [
            "-t",
            "mangle",
            op,
            "POSTROUTING",
            "-s",
            &format!("{ip}/32"),
            "-o",
            &d,
            "-m",
            "comment",
            "--comment",
            UPLINK_RULE,
            "-j",
            "CLASSIFY",
            "--set-class",
            class,
        ]
        .map(String::from)
    };
    for (ip, class) in &current {
        iptables(r, &rule("-D", ip, class))?;
    }
    for (ip, class) in &wanted {
        iptables(r, &rule("-A", ip, class))?;
    }
    let mut readback = uplink_rules(&list()?);
    readback.sort();
    if readback != wanted {
        return Err("Uplink CLASSIFY rules differ from approved mapping".into());
    }
    Ok(())
}

// Test demand, ceilings, classifiers, and readback without changing the real kernel.
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(name: &str, level: &str, minimum: u32, port: u16) -> ModelRegistration {
        ModelRegistration {
            requirements: serde_json::from_value(json!({"modelId":name,"node":"HPC",
                "qos":{"level":level,"minBandwidthMbps":minimum},
                "network":{"name":"pullpiri-wan-wwan0","wanIf":"wwan0"}}))
            .unwrap(),
            ip: Ipv4Addr::new(10, 200, 0, (port % 250) as u8),
            bridge: "cni-podman1".into(),
        }
    }
    #[test]
    fn uplink_keeps_an_unclassified_reserve_and_downlink_does_not() {
        assert_eq!(unclassified_reserve(Direction::Downlink, 100), 0);
        assert_eq!(
            (
                unclassified_reserve(Direction::Uplink, 100),
                unclassified_reserve(Direction::Uplink, 20),
                unclassified_reserve(Direction::Uplink, 2),
                unclassified_reserve(Direction::Uplink, 1)
            ),
            (5, 1, 1, 0)
        );
    }
    #[test]
    fn uplink_classify_rules_are_parsed_by_owner_comment() {
        let text = "-P POSTROUTING ACCEPT\n-A POSTROUTING -s 10.200.0.5/32 -o ppq-wan-up -m comment --comment pullpiri-qos-uplink -j CLASSIFY --set-class 7b:1\n-A POSTROUTING -s 10.9.0.1/32 -j MARK --set-xmark 0x1/0xffffffff";
        assert_eq!(
            uplink_rules(text),
            [("10.200.0.5".to_string(), "7b:1".to_string())]
        );
        let padded = "-A POSTROUTING -s 10.200.0.49/32 -o ppq-wan-up -m comment --comment pullpiri-qos-uplink -j CLASSIFY --set-class 007b:000a";
        assert_eq!(
            uplink_rules(padded),
            [("10.200.0.49".to_string(), "7b:a".to_string())]
        );
    }
    #[test]
    fn bands_follow_qos_level_then_registration_order() {
        let mut registrations = BTreeMap::new();
        let mut slots = BTreeMap::new();
        for (name, level, port) in [
            ("video", "BestEffort", 23102),
            ("map", "Deadline", 23104),
            ("phone", "Realtime", 23103),
            ("location", "Emergency", 23101),
            ("other", "BestEffort", 23105),
        ] {
            registrations.insert(name.to_string(), fixture(name, level, 0, port));
            slots = level_slots(&registrations, &slots).unwrap();
        }
        let order: Vec<_> = (0..5)
            .map(|s| slots.iter().find(|(_, v)| **v == s).unwrap().0.as_str())
            .collect();
        assert_eq!(order, ["location", "phone", "map", "video", "other"]);
        registrations.remove("phone");
        let compacted = level_slots(&registrations, &slots).unwrap();
        assert_eq!(compacted["location"], 0);
        assert_eq!(compacted["map"], 1);
        assert_eq!(compacted["other"], 3);
    }
    #[test]
    fn manager_validates_own_scope() {
        let mut r = fixture("app", "Emergency", 0, 23101);
        assert!(r.validate().is_ok());
        r.bridge = "bad/interface".into();
        assert!(r.validate().is_err());
    }
    #[test]
    fn demand_is_the_declared_target_or_saturated_when_unknown() {
        let r = fixture("location", "Emergency", 0, 23101);
        let mut registrations = BTreeMap::from([("location".to_string(), r)]);
        // No target: demand unknown, treated as saturated by the allocator (never guessed from throughput).
        assert_eq!(requests(&registrations)[0].demand_mbps, None);
        assert_eq!(
            allocate(35, &requests(&registrations)).unwrap().allocations[0].allocated_mbps,
            35.0
        );
        registrations
            .get_mut("location")
            .unwrap()
            .requirements
            .qos
            .target_bandwidth_mbps = Some(10);
        assert_eq!(requests(&registrations)[0].demand_mbps, Some(10.0));
        assert_eq!(
            allocate(8, &requests(&registrations)).unwrap().allocations[0].allocated_mbps,
            8.0
        );
        assert_eq!(
            allocate(35, &requests(&registrations)).unwrap().allocations[0].allocated_mbps,
            10.0
        );
    }
    #[test]
    fn tbf_floor_is_budgeted_without_borrowing() {
        let rates = tbf_rates(&[7.0, 1.0, 0.0, 0.0], 8).unwrap();
        assert_eq!(rates[2..], [8, 8]);
        assert!(rates.iter().sum::<u64>() + 1 <= 8000);
        assert!(tbf_rates(&vec![0.0; 126], 1).is_err());
        assert!(verify_tbf(&json!({"kind":"tbf","options":{"rate":1000}}), 8).is_ok());
        assert!(verify_tbf(&json!({"kind":"tbf","options":{"rate":125}}), 8).is_err());
    }
    #[test]
    fn overhead_uses_only_spare_budget_and_keeps_zero_floor() {
        assert_eq!(
            tbf_rates(&[7.0, 15.0, 30.0, 0.0], 87).unwrap(),
            [7420, 15900, 31800, 8]
        );
        for budget in 1..=100 {
            let rates = tbf_rates(&[7.0, 15.0, 30.0, 0.0], budget).unwrap();
            assert!(rates.iter().sum::<u64>() + 1 <= u64::from(budget) * 1000);
            assert_eq!(rates[3], 8);
        }
        let rates = tbf_rates(&[7.0, 15.0, 30.0], 52).unwrap();
        assert_eq!(rates, [7000, 15000, 29999]);
    }
    fn ip(n: u8) -> u32 {
        u32::from(Ipv4Addr::new(10, 200, 0, n))
    }
    fn filters(entries: &[(usize, u8)]) -> String {
        entries.iter().map(|(slot,n)| format!("filter protocol ip pref {} u32 *flowid 7a:{:x}\n match {:08x}/ffffffff at 16\n", 10+slot, 1+slot, ip(*n))).collect()
    }
    #[test]
    fn wan_ip_classifiers_are_preserved_rebuilt_and_verified() {
        let ips = [ip(2), ip(3), ip(4)];
        let valid = filters(&[(0, 2), (1, 3), (2, 4)]);
        for _ in 0..4 {
            assert!(classifier_commands("cni-podman1", &valid, &ips).is_empty());
        }
        assert!(verify_classifiers(&valid, &ips).is_ok());
        let fresh = classifier_commands("cni-podman1", "", &ips);
        assert_eq!(fresh.len(), 3);
        assert!(fresh[0].contains("match ip dst 10.200.0.2/32 flowid 7a:1"));
        assert!(verify_classifiers(&valid, &[ip(2), ip(3), ip(5)]).is_err());
        assert!(verify_classifiers(&format!("{valid}{valid}"), &ips).is_err());
        let dropped = valid.replacen("at 16\n", "at 16\n action order 1: gact action drop\n", 1);
        assert!(verify_classifiers(&dropped, &ips).is_err());
    }
    #[test]
    fn removing_a_model_changes_only_its_slot() {
        let valid = filters(&[(0, 2), (1, 9), (2, 3)]);
        assert_eq!(
            classifier_commands("cni-podman1", &valid, &[ip(2), 0, ip(3)]),
            ["filter del dev cni-podman1 protocol ip parent 7a: pref 11"]
        );
        let remaining = filters(&[(0, 2), (2, 3)]);
        assert!(classifier_commands("cni-podman1", &remaining, &[ip(2), 0, ip(3)]).is_empty());
        let added = classifier_commands("cni-podman1", &remaining, &[ip(2), ip(7), ip(3)]);
        assert_eq!(added.len(), 1);
        assert!(added[0].contains("pref 11") && added[0].contains("10.200.0.7/32"));
    }
    #[test]
    fn receiver_targets_follow_capacity_and_minimum_priority() {
        let registrations: BTreeMap<String, ModelRegistration> = [
            ("location", "Emergency", 3, 23101),
            ("videophone", "Realtime", 5, 23103),
            ("ivi", "BestEffort", 0, 23102),
        ]
        .into_iter()
        .map(|(name, level, minimum, port)| {
            let mut r = fixture(name, level, minimum, port);
            r.requirements.qos.target_bandwidth_mbps = Some(if minimum > 0 { minimum } else { 30 });
            (name.to_string(), r)
        })
        .collect();
        for (budget, expected) in [
            (100, [3.0, 5.0, 30.0]),
            (38, [3.0, 5.0, 30.0]),
            (10, [3.0, 5.0, 2.0]),
            (5, [3.0, 2.0, 0.0]),
        ] {
            let plan = allocate(budget, &requests(&registrations)).unwrap();
            for (name, target) in ["location", "videophone", "ivi"].into_iter().zip(expected) {
                assert_eq!(
                    plan.allocations
                        .iter()
                        .find(|a| a.model == name)
                        .unwrap()
                        .allocated_mbps,
                    target
                );
            }
        }
    }
}
