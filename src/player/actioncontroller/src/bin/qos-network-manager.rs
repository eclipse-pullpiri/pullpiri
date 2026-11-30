/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Apply Model requirements using QoSManager-owned network configuration.
use common::qos_binding::{ModelRegistration as ModelRequirements, identifier};
use common::qos_levels::{allocate, BandwidthRequest, QosLevel, PACKET_OVERHEAD_ALLOWANCE};
use common::qosnetwork::{qos_network_connection_server::{QosNetworkConnection, QosNetworkConnectionServer}, ModelRegistration as RpcRegistration, ModelRemoval, StateRequest, QosState, DemandReport};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tonic::{Request, Response, Status};
use common::qos_observation::{ObservationBatch, DeliveryFeedback, reconcile_with_feedback};

// Operator-owned configuration, loaded once by QoSManager; never accepted from an RPC caller.
#[derive(Clone, Debug, serde::Deserialize, PartialEq)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
struct NetworkConfig {
    namespace: String,
    egress_interface: String,
    budget_mbps: u32,
}
impl NetworkConfig {
    fn validate(&self) -> Result<(), String> {
        if !identifier(&self.namespace) || !identifier(&self.egress_interface) || !(1..=10000).contains(&self.budget_mbps) {
            return Err("Invalid QoSManager network configuration".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq)]
struct ModelRegistration {
    requirements: ModelRequirements,
    network: NetworkConfig,
}
impl std::ops::Deref for ModelRegistration {
    type Target = ModelRequirements;
    fn deref(&self) -> &Self::Target { &self.requirements }
}
impl ModelRegistration {
    fn validate(&self) -> Result<(), String> {
        self.requirements.validate()?;
        self.network.validate()?;
        if self.qos.min_bandwidth_mbps > self.network.budget_mbps {
            return Err("Model minimum exceeds QoSManager budget".into());
        }
        Ok(())
    }
}

// Keep registration, demand, and previous measurements in one synchronized state.
#[derive(Default)]
struct Manager {
    registrations: BTreeMap<String, ModelRegistration>,
    demands: BTreeMap<String, f64>,
    previous: Option<(Instant, BTreeMap<String, u64>)>,
    snapshot: Value,
    // Retain the latest observation batch and local arrival time for capacity changes.
    observation: Option<(ObservationBatch, Instant)>,
    version: u64,
    // Keep other TCP flows on stable class identifiers when Models change.
    slots: BTreeMap<String, usize>,
    feedback: BTreeMap<String, DeliveryFeedback>,
}

// Check the approved namespace and node before executing argument-based commands.
fn tc(r: &ModelRegistration, args: &[String]) -> Result<String, String> {
    r.validate()?;
    let allowed = std::env::var("PULLPIRI_QOS_NAMESPACES").map_err(|_| "Missing QoS namespace allowlist")?;
    if !allowed.split(',').any(|n| n == r.network.namespace) { return Err("QoS namespace is not authorized".into()); }
    let node = std::env::var("PULLPIRI_QOS_NODE").map_err(|_| "Missing QoS node identity")?;
    if r.node != node { return Err("Registration targets a different HPC".into()); }
    let output = Command::new("ip").args(["netns", "exec", &r.network.namespace, "tc"]).args(args)
        .output().map_err(|e| e.to_string())?;
    if !output.status.success() { return Err(String::from_utf8_lossy(&output.stderr).trim().into()); }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}
// Apply the same authorization checks to internally generated commands.
fn command(r: &ModelRegistration, text: &str) -> Result<String, String> {
    tc(r, &text.split_whitespace().map(String::from).collect::<Vec<_>>())
}
// Cap reported demand by the approved target without guessing unknown demand.
fn requests(registrations: &BTreeMap<String, ModelRegistration>, demands: &BTreeMap<String, f64>) -> Vec<BandwidthRequest> {
    registrations.values().map(|r| BandwidthRequest {model:r.model_id.clone(),qos:Some(r.qos.clone()),active:true,
        demand_mbps:match (r.qos.target_bandwidth_mbps.map(f64::from), demands.get(&r.model_id).copied()) {
            (Some(cap), Some(demand)) => Some(cap.min(demand)),
            (cap, demand) => cap.or(demand),
        }}).collect()
}
// Use operator-provided capacity capped by the manager budget, not simulator internals.
fn capacity_budget(r: &ModelRegistration) -> Result<u32, String> {
    let Ok(path) = std::env::var("PULLPIRI_QOS_CAPACITY_FILE") else {return Ok(r.network.budget_mbps);};
    let raw = std::fs::read_to_string(path).map_err(|e|e.to_string())?;
    let value: Value = serde_json::from_str(&raw).map_err(|e|e.to_string())?;
    let capacity = value["capacityMbps"].as_u64().filter(|v| *v <= 10000).ok_or("Invalid capacityMbps")?;
    let observed = value["observedUnixMs"].as_u64().ok_or("Missing capacity timestamp")?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_millis() as u64;
    if observed > now + 1000 || now.saturating_sub(observed) > 5000 {return Err("Stale capacity observation".into());}
    // Leave link-disconnection handling to the capacity provider and use a positive kernel budget.
    Ok((capacity as u32).min(r.network.budget_mbps).max(1))
}
// Use independent PRIO/TBF leaves to avoid cross-flow token blocking.
// Represent zero allocation as 1,000 bytes/s without changing TCP windows.
fn tbf_rates(allocations: &[f64], budget: u32) -> Result<Vec<u64>, String> {
    let mut rates: Vec<u64> = allocations.iter().map(|a| ((*a * 1000.0).floor() as u64).max(8)).collect();
    let available = u64::from(budget) * 1000;
    let mut excess = (rates.iter().sum::<u64>() + 1).saturating_sub(available);
    for rate in rates.iter_mut().rev() {
        let reduction = excess.min(rate.saturating_sub(8));
        *rate -= reduction;
        excess -= reduction;
    }
    if excess != 0 { return Err("Budget cannot accommodate the per-flow 1KB/s floors".into()); }
    // Use only idle approved capacity for packet overhead; never inflate a saturated budget.
    let spare = available.saturating_sub(rates.iter().sum::<u64>() + 1);
    let wanted: Vec<u64> = allocations.iter().map(|a| (*a * 1000.0 * PACKET_OVERHEAD_ALLOWANCE).floor() as u64).collect();
    let total: u64 = wanted.iter().sum();
    let grant = spare.min(total);
    if total > 0 {
        for (rate, overhead) in rates.iter_mut().zip(wanted) {
            *rate += (u128::from(grant) * u128::from(overhead) / u128::from(total)) as u64;
        }
    }
    Ok(rates)
}

fn verify_tbf(qdisc: &Value, rate_kbit: u64) -> Result<(), String> {
    let rate = qdisc["options"]["rate"].as_u64().or_else(||qdisc["rate"].as_u64());
    if qdisc["kind"] != "tbf" || rate != Some(rate_kbit * 125) {
        return Err("Kernel TBF rate differs from planned settings".into());
    }
    Ok(())
}

fn apply_tbf(r: &ModelRegistration, class: &str, handle: &str, rate: u64, existing: &[Value]) -> Result<(), String> {
    let found = existing.iter().find(|q|q["parent"]==class && q["handle"]==handle);
    if found.is_some_and(|q|verify_tbf(q,rate).is_ok()) {return Ok(());}
    if found.is_some_and(|q|q["kind"]!="tbf") {return Err("Non-owned leaf queue".into());}
    let operation=if found.is_some() {"change"} else {"add"};
    command(r,&format!("qdisc {operation} dev {} parent {class} handle {handle} tbf rate {rate}kbit burst 1600 limit 262144",r.network.egress_interface))?;
    Ok(())
}
// Preserve valid classifiers across capacity-only updates.
fn classifier_commands(device: &str, existing: &str, ports: &[u16]) -> Vec<String> {
    if verify_classifiers(existing, ports).is_ok() {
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
                selected = words.windows(2).any(|p| p[0]=="pref" && p[1]==priority.to_string());
            }
            if selected { section.push_str(line); section.push('\n'); }
        }
        let port = ports.get(index).copied().unwrap_or(0);
        let mut expected = vec![0; index+1];
        expected[index] = port;
        if verify_classifiers(&section, &expected).is_ok() { continue; }
        if !section.is_empty() {
            commands.push(format!("filter del dev {device} protocol ip parent 7a: pref {priority}"));
        }
        if port != 0 {
            commands.push(format!("filter add dev {device} protocol ip parent 7a: pref {priority} u32 match ip protocol 6 0xff match ip dport {port} 0xffff flowid 7a:{:x}", 1+index));
        }
    }
    commands
}
// Verify port-to-class mappings and reject unexpected drop actions.
fn verify_classifiers(text: &str, ports: &[u16]) -> Result<(), String> {
    let mut observed = Vec::new();
    let mut class = None;
    let mut drops = Vec::new();
    let mut port = None;
    for line in text.lines() {
        let words: Vec<_> = line.split_whitespace().collect();
        if let Some(index) = words.iter().position(|word| word.trim_start_matches('*') == "flowid") {
            class = words.get(index+1).map(|value| value.to_string());
        }
        if words.first() == Some(&"match") && words.get(2) == Some(&"at") && words.get(3) == Some(&"20") {
            let target = class.take().unwrap_or_default();
            if target != "7a:10" { observed.push((target, words[1].to_string())); }
            port = words[1].split('/').next().and_then(|value|u16::from_str_radix(value,16).ok());
        }
        if words.contains(&"drop") { if let Some(port) = port { drops.push(port); } }
    }
    let expected: Vec<_> = ports.iter().enumerate().filter(|(_, port)| **port != 0).map(|(index, port)|
        (format!("7a:{:x}",1+index),format!("{port:08x}/0000ffff"))).collect();
    if observed != expected { return Err("Kernel TCP classifiers differ from approved Model port/class mapping".into()); }
    if !drops.is_empty() { return Err("Unexpected packet-drop rule in receive-suspension policy".into()); }
    Ok(())
}
// Require both queue settings and classifier readback to match the approved scope.
// Recompute Deadline demand from current observations and capacity, not old acceleration.
fn apply(registrations: &BTreeMap<String, ModelRegistration>, demands: &BTreeMap<String, f64>, observation: Option<&(ObservationBatch, Instant)>, slots: &BTreeMap<String, usize>, feedback: &BTreeMap<String, DeliveryFeedback>) -> Result<Value, String> {
    let Some(first) = registrations.values().next() else { return Ok(json!({"allocations":[]})); };
    let mut trace = common::runtime_trace::Call::new("QosNetworkManager", "Kernel", "ApplyNetworkClasses");
    if registrations.values().any(|r| r.network != first.network) { return Err("This node service currently accepts one manager network scope".into()); }
    // Limit registrations until multi-interface ownership is supported.
    if registrations.len() > 15 { return Err("QoS network scope supports at most 15 flows".into()); }
    let mut ports = std::collections::BTreeSet::new();
    for r in registrations.values() {
        r.validate()?;
        if !ports.insert(r.qos.destination_port.unwrap()) { return Err("Overlapping TCP destination classifiers".into()); }
    }
    let mut used_slots = std::collections::BTreeSet::new();
    for id in registrations.keys() {
        let slot = slots.get(id).ok_or("Missing stable Model slot")?;
        if *slot >= 15 || !used_slots.insert(*slot) { return Err("Invalid or duplicate Model slot".into()); }
    }
    let d = &first.network.egress_interface;
    let budget = capacity_budget(first)?; // Validate Deadline rates and allocations before changing the kernel.
    let mut input = requests(registrations, demands);
    let mut details = BTreeMap::new();
    if let Some((batch, at)) = observation {
        if !batch.paused && at.elapsed().as_secs_f64() > 5.0 {
            return Err("Application observation expired; last verified settings retained".into());
        }
        details = reconcile_with_feedback(budget, &mut input, batch, at.elapsed().as_secs_f64(), feedback)?;
    }
    let plan = allocate(budget, &input)?;
    let existing = command(first, &format!("qdisc show dev {d}"))?;
    if !existing.contains("qdisc prio 7a:") {
        if !existing.lines().all(|l| l.contains("noqueue") || l.contains("clsact") || l.is_empty()) {
            return Err("Non-owned egress queue exists; explicit idle migration required".into());
        }
        command(first, &format!("qdisc add dev {d} root handle 7a: prio bands 16 priomap 15 15 15 15 15 15 15 15 15 15 15 15 15 15 15 15"))?;
    }
    let before: Vec<Value> = serde_json::from_str(&command(first,&format!("-j qdisc show dev {d}"))?).map_err(|e|e.to_string())?;
    apply_tbf(first,"7a:10","999:",1,&before)?;
    let rates=tbf_rates(&plan.allocations.iter().map(|a|a.allocated_mbps).collect::<Vec<_>>(),budget)?;
    let mut allocations=Vec::new();
    for (position,(r,a)) in registrations.values().zip(&plan.allocations).enumerate() {
        let index = slots[&r.model_id];
        let class=format!("7a:{:x}",1+index);
        let handle=format!("{:x}:",0x100+index);
        apply_tbf(first,&class,&handle,rates[position],&before)?;
        let priority=match r.qos.level {QosLevel::Emergency=>0,QosLevel::Realtime=>1,QosLevel::Deadline=>2,QosLevel::BestEffort=>3,QosLevel::None=>4};
        allocations.push(json!({"model":r.model_id,"level":r.qos.level,"minBandwidthMbps":r.qos.min_bandwidth_mbps,
            "destinationPort":r.qos.destination_port,"demandMbps":a.demand_mbps,"demandKnown":a.demand_mbps.is_some(),
            "classId":class,"allocatedMbps":a.allocated_mbps,"kernelRateMbps":rates[position] as f64/1000.0,
            "overheadAllowanceMbps":(rates[position] as f64/1000.0-a.allocated_mbps).max(0.0),
            "unmetMinimumMbps":a.unmet_minimum_mbps,"priorityRank":priority,"borrowCeilMbps":rates[position] as f64/1000.0,
            "blocked":false,"receiveSuspended":false}));
    }
    for allocation in &allocations {
        if let Some(detail) = details.get_mut(allocation["model"].as_str().unwrap_or_default()) {
            detail.at_risk = !detail.complete && (detail.seconds_left <= 0.0 ||
                allocation["allocatedMbps"].as_f64().unwrap_or(0.0) * detail.delivery_efficiency + 0.001 < detail.required_mbps);
        }
    }
    let mut ports = vec![0; 15];
    for r in registrations.values() { ports[slots[&r.model_id]] = r.qos.destination_port.unwrap(); }
    let existing_filters = command(first, &format!("filter show dev {d} parent 7a:"))?;
    for args in classifier_commands(d, &existing_filters, &ports) { command(first, &args)?; }
    if !existing_filters.contains("pref 100") {
        command(first,&format!("filter add dev {d} protocol all parent 7a: pref 100 matchall classid 7a:10"))?;
    }
    verify_classifiers(&command(first, &format!("filter show dev {d} parent 7a:"))?, &ports)?;
    let queues: Vec<Value> = serde_json::from_str(&command(first,&format!("-j qdisc show dev {d}"))?).map_err(|e|e.to_string())?;
    for (a,rate) in allocations.iter().zip(&rates) {
        let leaf=queues.iter().find(|q|q["parent"]==a["classId"]).ok_or("Missing TBF leaf")?;
        verify_tbf(leaf,*rate)?;
    }
    trace.success();
    // Expose verified settings separately from actual transmission success.
    Ok(json!({"budgetMbps":budget,"degraded":plan.degraded,"allocations":allocations,"verified":true,
        "deadlineDetails":details,"settingsVerified":true,"decisionOwner":"Pullpiri",
        "scheduler":"prio-tbf","zeroAllocation":"tbf-floor-1KB-per-second","classifiersVerified":true,"capacitySource":"operator-configured-capacity-capped-by-approved-budget","borrowing":"disabled; per-flow TBF ceiling","quantization":"8kbit minimum per flow; includes maintenance traffic, not strict zero"}))
}

impl Manager {
    // Commit registration state only after the new kernel plan succeeds.
    fn register(&mut self, r: ModelRegistration) -> Result<(), String> {
        if self.registrations.get(&r.model_id)==Some(&r) { return Ok(()); }
        if self.registrations.contains_key(&r.model_id) { return Err("Use remove before changing an existing registration".into()); }
        let mut slots = self.slots.clone();
        let slot = (0..15).find(|s| !slots.values().any(|v| v==s)).ok_or("No free Model slot")?;
        slots.insert(r.model_id.clone(),slot);
        let mut next = self.registrations.clone(); next.insert(r.model_id.clone(),r);
        let plan = apply(&next, &self.demands, None, &slots, &BTreeMap::new())?;
        self.slots=slots;
        self.observation=None;
        self.feedback.clear();
        self.registrations=next; self.previous=None;
        self.snapshot=json!({"source":"pullpiri-qos-network-manager","policy":plan,"flows":[],"error":null});
        Ok(())
    }
    // Remove only the terminated Model and redistribute capacity to surviving applications.
    fn remove(&mut self, id: &str) -> Result<(), String> {
        let Some(old)=self.registrations.get(id).cloned() else { return Ok(()); };
        let mut next=self.registrations.clone(); next.remove(id);
        let d=&old.network.egress_interface; // Delete the root only after the last Model; preserve other queues and class identifiers.
        let existing=command(&old,&format!("qdisc show dev {d}"))?;
        if !existing.contains("qdisc prio 7a:") { return Err("Owned queue disappeared; refusing destructive cleanup".into()); }
        let mut slots=self.slots.clone();
        let removed_slot=slots.remove(id).ok_or("Missing removed Model slot")?;
        let mut observation=self.observation.clone();
        if let Some((batch,_))=&mut observation { batch.applications.retain(|a|a.model_id!=id); }
        let plan=if next.is_empty() {
            command(&old,&format!("qdisc del dev {d} root handle 7a:"))?;
            observation=None;
            json!({"allocations":[]})
        } else {
            let plan=apply(&next, &self.demands, observation.as_ref(), &slots, &self.feedback)?;
            let queues: Vec<Value>=serde_json::from_str(&command(&old,&format!("-j qdisc show dev {d}"))?).map_err(|e|e.to_string())?;
            let class=format!("7a:{:x}",removed_slot+1);
            if queues.iter().any(|q|q["parent"]==class) {
                command(&old,&format!("qdisc del dev {d} parent {class} handle {:x}:",0x100+removed_slot))?;
            }
            plan
        };
        self.observation=observation;
        self.slots=slots;
        self.demands.remove(id);
        self.feedback.remove(id);
        self.registrations=next; self.previous=None;
        self.snapshot=json!({"source":"pullpiri-qos-network-manager","policy":plan,"flows":[],"error":null});
        Ok(())
    }
    // Reconcile capacity changes and measure throughput from kernel byte-counter deltas.
    fn tick(&mut self) -> Result<(), String> {
        let Some(r)=self.registrations.values().next() else {return Ok(());};
        let budget = capacity_budget(r)?;
        // Keep the last settings and report an error when observations expire.
        if self.observation.as_ref().is_some_and(|(b,at)| !b.paused && at.elapsed().as_secs_f64()>5.0) {
            return Err("Application observation expired; last verified settings retained".into());
        }
        if self.snapshot["policy"]["budgetMbps"].as_u64()!=Some(u64::from(budget)) {
            self.snapshot["policy"] = apply(&self.registrations, &self.demands, self.observation.as_ref(), &self.slots, &self.feedback)?;
            self.version+=1;
            self.snapshot["policy"]["planVersion"]=json!(self.version);
        }
        let raw=command(r,&format!("-s class show dev {}",r.network.egress_interface))?;
        let mut counters=BTreeMap::new(); let mut class=String::new();
        for line in raw.lines() {
            let f:Vec<_>=line.split_whitespace().collect();
            if f.first()==Some(&"class") {class=f.get(2).unwrap_or(&"").to_string();}
            if f.first()==Some(&"Sent") {counters.insert(class.clone(),f.get(1).ok_or("Missing bytes")?.parse::<u64>().map_err(|_|"Invalid class bytes")?);}
        }
        let now=Instant::now(); let mut flows=Vec::new();
        for r in self.registrations.values() {
            let index=self.slots[&r.model_id];
            let class=format!("7a:{:x}",1+index);
            let bytes=*counters.get(&class).ok_or("Missing managed class statistics")?;
            // Do not fabricate an initial rate or hide a reset kernel counter.
            let throughput=if let Some((at,old))=&self.previous {
                let last=*old.get(&class).ok_or("Previous class counter missing")?;
                if bytes<last {return Err("Kernel counters reset".into());}
                Some((bytes-last) as f64*8.0/now.duration_since(*at).as_secs_f64()/1e6)
            } else {None};
            // Report observed transmission independently of verified settings.
            flows.push(json!({"model":r.model_id,"port":r.qos.destination_port,"level":r.qos.level,"bytes":bytes,"throughputMbps":throughput,
                "transmissionObserved":throughput.is_some_and(|v|v>0.0)}));
        }
        self.previous=Some((now,counters));
        self.snapshot["flows"]=json!(flows);
        self.snapshot["measurementUnixMs"]=json!(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_millis() as u64);
        self.snapshot["error"]=Value::Null;
        Ok(())
    }
}
struct Service(Arc<Mutex<Manager>>, NetworkConfig); // Own configuration separately from caller requirements.
// Accept loopback callers only until authenticated remote transport is implemented.
fn permit<T>(r:&Request<T>)->Result<(),Status> {
    if !r.remote_addr().is_some_and(|a| a.ip().is_loopback()) {return Err(Status::permission_denied("Node-local loopback QoS API only"));}
    Ok(())
}

// Test demand, ceilings, classifiers, and readback without changing the real kernel.
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(name: &str, level: &str, minimum: u32, port: u16) -> ModelRegistration {
        ModelRegistration {
            requirements: serde_json::from_value(json!({"modelId":name,"node":"HPC",
                "qos":{"level":level,"minBandwidthMbps":minimum,"destinationPort":port}})).unwrap(),
            network: NetworkConfig {namespace:"test".into(),egress_interface:"out0".into(),budget_mbps:100},
        }
    }
    #[test]
    fn manager_validates_own_scope_and_budget() {
        let mut r=fixture("app","Emergency",101,23101);
        assert!(r.validate().is_err());
        r.requirements.qos.min_bandwidth_mbps=0;
        assert!(r.validate().is_ok());
        r.network.egress_interface="bad/interface".into();
        assert!(r.validate().is_err());
    }
    #[test]
    fn reported_demand_is_not_replaced_by_shaped_throughput_or_guesses() {
        let r = fixture("location", "Emergency", 0, 23101);
        let mut registrations=BTreeMap::from([("location".to_string(),r)]);
        assert_eq!(requests(&registrations,&BTreeMap::new())[0].demand_mbps,None);
        let demands=BTreeMap::from([("location".to_string(),10.0)]);
        assert_eq!(requests(&registrations,&demands)[0].demand_mbps,Some(10.0));
        assert_eq!(allocate(8,&requests(&registrations,&demands)).unwrap().allocations[0].allocated_mbps,8.0);
        assert_eq!(allocate(35,&requests(&registrations,&demands)).unwrap().allocations[0].allocated_mbps,10.0);
        registrations.get_mut("location").unwrap().requirements.qos.target_bandwidth_mbps=Some(5);
        assert_eq!(requests(&registrations,&demands)[0].demand_mbps,Some(5.0));
    }
    #[test]
    fn tbf_floor_is_budgeted_without_borrowing() {
        let rates=tbf_rates(&[7.0,1.0,0.0,0.0],8).unwrap();
        assert_eq!(rates[2..],[8,8]);
        assert!(rates.iter().sum::<u64>()+1<=8000);
        assert!(tbf_rates(&vec![0.0; 126],1).is_err());
        assert!(verify_tbf(&json!({"kind":"tbf","options":{"rate":1000}}),8).is_ok());
        assert!(verify_tbf(&json!({"kind":"tbf","options":{"rate":125}}),8).is_err());
    }
    #[test]
    fn overhead_uses_only_spare_budget_and_keeps_zero_floor() {
        assert_eq!(tbf_rates(&[7.0,15.0,30.0,0.0],87).unwrap(),[7420,15900,31800,8]);
        for budget in 1..=100 {
            let rates=tbf_rates(&[7.0,15.0,30.0,0.0],budget).unwrap();
            assert!(rates.iter().sum::<u64>()+1<=u64::from(budget)*1000);
            assert_eq!(rates[3],8);
        }
        let rates=tbf_rates(&[7.0,15.0,30.0],52).unwrap();
        assert_eq!(rates,[7000,15000,29999]);
    }
    #[test]
    fn capacity_updates_preserve_valid_tcp_classifiers() {
        let valid = "filter *flowid 7a:1 not_in_hw\n match 00005a3d/0000ffff at 20\nfilter *flowid 7a:2 not_in_hw\n match 00005a3e/0000ffff at 20\nfilter *flowid 7a:3 not_in_hw\n match 00005a3f/0000ffff at 20";
        let ports = [23101, 23102, 23103];
        // Preserve valid TCP classification across repeated wireless capacity changes.
        for _ in 0..4 {
            assert!(classifier_commands("out0", valid, &ports).is_empty());
        }
        assert!(!classifier_commands("out0", "", &ports).is_empty());
        assert!(!classifier_commands("out0", valid, &[23101, 23102, 23104]).is_empty());
        assert!(!classifier_commands("out0", &format!("{valid}\n{valid}"), &ports).is_empty());
        let dropped = valid.replace("match 00005a3e/0000ffff at 20", "match 00005a3e/0000ffff at 20\n action order 1: gact action drop");
        assert!(!classifier_commands("out0", &dropped, &ports).is_empty());
    }
    #[test]
    fn classifier_rebuild_removes_stale_and_duplicate_rules() {
        let old = "filter parent 7a: protocol ip pref 10 u32\nfilter parent 7a: protocol ip pref 11 u32\nfilter parent 7a: protocol ip pref 11 u32\nfilter parent 7a: protocol ip pref 12 u32";
        let commands = classifier_commands("out0",old,&[23101,23102,23103]);
        assert_eq!(commands.len(),6);
        assert_eq!(commands.iter().filter(|s|s.contains("filter del")).count(),3);
        assert!(commands[3].contains("dport 23102 0xffff flowid 7a:2"));
        assert!(commands.iter().all(|s|!s.contains("action drop")));
        assert!(commands[5].contains("dport 23103 0xffff flowid 7a:3"));
    }
    #[test]
    fn classifier_readback_rejects_old_port_mapping_and_duplicates() {
        let valid = "filter *flowid 7a:1 not_in_hw\n match 00005a3d/0000ffff at 20\nfilter *flowid 7a:2 not_in_hw\n match 00005a3e/0000ffff at 20\nfilter *flowid 7a:3 not_in_hw\n match 00005a3f/0000ffff at 20";
        assert!(verify_classifiers(&valid,&[23101,23102,23103]).is_ok());
        assert!(verify_classifiers(&valid.replace("00005a3e","00005a3f"),&[23101,23102,23103]).is_err());
        assert!(verify_classifiers(&format!("{valid}\n{valid}"),&[23101,23102,23103]).is_err());
        let dropped = valid.replace("match 00005a3e/0000ffff at 20", "match 00005a3e/0000ffff at 20\n action order 1: gact action drop");
        assert!(verify_classifiers(&dropped,&[23101,23102,23103]).is_err());
    }

    #[test]
    fn removing_deadline_preserves_other_classifiers_and_slots() {
        let valid = "filter protocol ip pref 10 u32 *flowid 7a:1\n match 00005a3d/0000ffff at 20\nfilter protocol ip pref 11 u32 *flowid 7a:2\n match 00005a40/0000ffff at 20\nfilter protocol ip pref 12 u32 *flowid 7a:3\n match 00005a3e/0000ffff at 20\nfilter protocol ip pref 13 u32 *flowid 7a:4\n match 00005a3f/0000ffff at 20";
        assert!(classifier_commands("out0",valid,&[23101,23104,23102,23103]).is_empty());
        assert_eq!(classifier_commands("out0",valid,&[23101,0,23102,23103]),
            ["filter del dev out0 protocol ip parent 7a: pref 11"]);
        let remaining=valid.lines().filter(|l| !l.contains("pref 11") && !l.contains("00005a40")).collect::<Vec<_>>().join("\n");
        assert!(verify_classifiers(&remaining,&[23101,0,23102,23103]).is_ok());
        assert!(classifier_commands("out0",&remaining,&[23101,0,23102,23103]).is_empty());
        let added=classifier_commands("out0",&remaining,&[23101,23105,23102,23103]);
        assert_eq!(added.len(),1);
        assert!(added[0].contains("pref 11") && added[0].contains("dport 23105"));
    }
    #[test]
    fn receiver_targets_follow_capacity_and_minimum_priority() {
        let registrations: BTreeMap<String, ModelRegistration> = [("location", "Emergency", 3, 23101),
            ("videophone", "Realtime", 5, 23103), ("ivi", "BestEffort", 0, 23102)].into_iter().map(|(name, level, minimum, port)| {
            let mut r = fixture(name, level, minimum, port);
            r.requirements.qos.target_bandwidth_mbps=Some(if minimum>0 {minimum} else {30});
            (name.to_string(), r)
        }).collect();
        for (budget, expected) in [(100, [3.0, 5.0, 30.0]), (38, [3.0, 5.0, 30.0]), (10, [3.0, 5.0, 2.0]), (5, [3.0, 2.0, 0.0])] {
            let plan = allocate(budget, &requests(&registrations, &BTreeMap::new())).unwrap();
            for (name, target) in ["location", "videophone", "ivi"].into_iter().zip(expected) {
                assert_eq!(plan.allocations.iter().find(|a|a.model==name).unwrap().allocated_mbps, target);
            }
        }
    }

}
// Validate RPC inputs and manager configuration at the execution boundary.
#[tonic::async_trait]
impl QosNetworkConnection for Service {
    // Validate a complete batch and commit it only after successful application.
    async fn report_observations(&self, r:Request<common::qosnetwork::ObservationBatch>)->Result<Response<QosState>,Status> {
        permit(&r)?;
        let batch: ObservationBatch=serde_json::from_str(&r.into_inner().json).map_err(|e|Status::invalid_argument(e.to_string()))?;
        let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|Status::internal(e.to_string()))?.as_millis() as u64;
        batch.validate(now).map_err(Status::invalid_argument)?;
        let mut s=self.0.lock().map_err(|_|Status::internal("QoS lock poisoned"))?;
        if batch.applications.len()!=s.registrations.len() || batch.applications.iter().any(|a|!s.registrations.contains_key(&a.model_id)) {
            return Err(Status::failed_precondition("Observation must cover the current registration set"));
        }
        if let Some((old,_))=&s.observation {
            if batch.sequence<=old.sequence || batch.observed_unix_ms<old.observed_unix_ms {
                return Err(Status::failed_precondition("Old observation sequence"));
            }
            if batch.applications.iter().any(|a|old.applications.iter().any(|p|p.model_id==a.model_id && a.received_bytes<p.received_bytes)) {
                return Err(Status::invalid_argument("Progress counter moved backwards"));
            }
        }
        let mut feedback=s.feedback.clone();
        for a in &batch.applications {
            let allocation=s.snapshot["policy"]["allocations"].as_array()
                .and_then(|items|items.iter().find(|p|p["model"]==a.model_id))
                .and_then(|p|p["allocatedMbps"].as_f64()).unwrap_or(0.0);
            feedback.entry(a.model_id.clone()).or_default()
                .observe(a.received_bytes,batch.observed_unix_ms,batch.paused,allocation);
        }
        let next=(batch,Instant::now());
        let plan=match apply(&s.registrations,&s.demands,Some(&next),&s.slots,&feedback) {
            Ok(plan)=>plan,
            Err(e)=>{s.snapshot["error"]=json!(e);s.snapshot["policy"]["verified"]=json!(false);return Err(Status::failed_precondition(e));}
        };
        s.observation=Some(next);s.version+=1;
        s.feedback=feedback;
        s.snapshot["policy"]=plan;s.snapshot["policy"]["planVersion"]=json!(s.version);s.snapshot["error"]=Value::Null;
        Ok(Response::new(QosState{json:s.snapshot.to_string()}))
    }
    // Reallocate only when a valid registered demand changes.
    async fn report_demand(&self, r:Request<DemandReport>)->Result<Response<QosState>,Status> {
        permit(&r)?;
        let report=r.into_inner();
        if !report.demand_mbps.is_finite() || !(0.0..=1_000_000.0).contains(&report.demand_mbps) {
            return Err(Status::invalid_argument("Demand must be finite and 0..1000000 Mbps"));
        }
        let mut s=self.0.lock().map_err(|_|Status::internal("QoS lock poisoned"))?;
        if !s.registrations.contains_key(&report.model_id) { return Err(Status::not_found("Model is not registered")); }
        // Do not let legacy demand reports overwrite product-owned Deadline calculations.
        if s.observation.is_some() || s.registrations.values().any(|r|r.qos.level==QosLevel::Deadline) {
            return Err(Status::failed_precondition("Use raw observation batches; Deadline targets are product-owned"));
        }
        if s.demands.get(&report.model_id)!=Some(&report.demand_mbps) {
            let mut next=s.demands.clone();next.insert(report.model_id,report.demand_mbps);
            let plan=apply(&s.registrations,&next,None,&s.slots,&BTreeMap::new()).map_err(Status::failed_precondition)?;
            s.demands=next;s.snapshot["policy"]=plan;
        }
        Ok(Response::new(QosState{json:s.snapshot.to_string()}))
    }
    // Validate Model requirements using the manager's own network configuration.
    async fn register_model(&self,r:Request<RpcRegistration>)->Result<Response<QosState>,Status> {
        permit(&r)?;
        let requirements:ModelRequirements=serde_json::from_str(&r.into_inner().registration_json).map_err(|e|Status::invalid_argument(format!("{e}")))?;
        let registration=ModelRegistration {requirements, network:self.1.clone()};
        registration.validate().map_err(Status::invalid_argument)?;
        let node=std::env::var("PULLPIRI_QOS_NODE").map_err(|_|Status::failed_precondition("Missing QoS node identity"))?;
        if registration.node!=node {return Err(Status::permission_denied("Registration targets a different node"));}
        let mut s=self.0.lock().map_err(|_|Status::internal("QoS lock poisoned"))?;
        if let Err(e)=s.register(registration) {s.snapshot["error"]=json!(e);return Err(Status::failed_precondition(e));}
        Ok(Response::new(QosState{json:s.snapshot.to_string()}))
    }
    // Remove registration under the same lock used by measurements.
    async fn remove_model(&self,r:Request<ModelRemoval>)->Result<Response<QosState>,Status> {
        permit(&r)?;
        let mut s=self.0.lock().map_err(|_|Status::internal("QoS lock poisoned"))?;
        s.remove(&r.into_inner().model_id).map_err(Status::failed_precondition)?;
        Ok(Response::new(QosState{json:s.snapshot.to_string()}))
    }
    // Return the latest verified snapshot without changing the kernel.
    async fn get_state(&self,r:Request<StateRequest>)->Result<Response<QosState>,Status> {
        permit(&r)?;
        let s=self.0.lock().map_err(|_|Status::internal("QoS lock poisoned"))?;
        Ok(Response::new(QosState{json:s.snapshot.to_string()}))
    }
}
// Collect actual statistics every 100 ms independently of Web playback.
#[tokio::main]
async fn main()->Result<(),Box<dyn std::error::Error>> {
    let addr:std::net::SocketAddr=std::env::var("PULLPIRI_QOS_LISTEN").unwrap_or_else(|_|"127.0.0.1:50093".into()).parse()?;
    if !addr.ip().is_loopback() {return Err("Only loopback binding supported until authenticated HPC transport is implemented".into());}
    let path=std::env::var("PULLPIRI_QOS_CONFIG")?;
    let network:NetworkConfig=serde_json::from_str(&std::fs::read_to_string(path)?)?;
    network.validate()?;
    let allowed=std::env::var("PULLPIRI_QOS_NAMESPACES")?;
    if !allowed.split(',').any(|n|n==network.namespace) {return Err("QoS namespace is not authorized".into());}
    if !identifier(&std::env::var("PULLPIRI_QOS_NODE")?) {return Err("Invalid QoS node identity".into());}
    let manager=Arc::new(Mutex::new(Manager{snapshot:json!({"source":"pullpiri-qos-network-manager","policy":null,"flows":[],"error":null}),..Manager::default()}));
    let worker=Arc::clone(&manager);
    std::thread::spawn(move||loop {
        std::thread::sleep(std::time::Duration::from_millis(100));
        // Clear verification flags after failures or expired observations.
        if let Ok(mut s)=worker.lock() {if let Err(e)=s.tick(){s.previous=None;s.snapshot["flows"]=json!([]);s.snapshot["error"]=json!(e);s.snapshot["policy"]["verified"]=json!(false);s.snapshot["policy"]["settingsVerified"]=json!(false);}}
    });
    tonic::transport::Server::builder().add_service(QosNetworkConnectionServer::new(Service(manager, network))).serve(addr).await?;
    Ok(())
}
