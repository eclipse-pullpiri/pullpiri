/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! QoS Manager: attaches Models to their `networkType: wan` Network and shapes traffic per Model WAN IP,
//! with independent Downlink (WAN bridge) and Uplink (modem interface) lanes.
mod allocation;
mod borrowing;
mod bpf;
mod netlink;
mod observation;
mod podman_guard;
mod rpc;
mod tc;
mod wan;

use crate::observation::{DeliveryFeedback, ObservationBatch};
use common::qosnetwork::qos_network_connection_server::QosNetworkConnectionServer;
use common::spec::artifact::network::qos::binding::{
    identifier, ModelRegistration as ModelRequirements,
};
use common::spec::artifact::network::qos::types::Direction;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tc::{apply, capacity_budget, level_slots};

// Registration plus the WAN attachment resolved on this node (Model WAN IP and host bridge).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ModelRegistration {
    pub(crate) requirements: ModelRequirements,
    pub(crate) ip: Ipv4Addr,
    pub(crate) bridge: String,
}
impl std::ops::Deref for ModelRegistration {
    type Target = ModelRequirements;
    fn deref(&self) -> &Self::Target {
        &self.requirements
    }
}
impl ModelRegistration {
    fn validate(&self) -> Result<(), String> {
        self.requirements.validate()?;
        if !identifier(&self.bridge) {
            return Err("Invalid WAN bridge interface".into());
        }
        Ok(())
    }
    /// Egress device shaped for this direction: WAN bridge (Downlink) or modem uplink (Uplink).
    pub(crate) fn device(&self) -> &str {
        match self.direction {
            Direction::Downlink => &self.bridge,
            Direction::Uplink => &self.network.wan_if,
        }
    }
    /// HTB qdisc major handle per direction.
    pub(crate) fn handle(&self) -> &'static str {
        match self.direction {
            Direction::Downlink => "7a",
            Direction::Uplink => "7b",
        }
    }
}

/// Per-Model WAN attachment lookups gathered outside the lock.
type AttachResults = Vec<(String, Result<wan::Attachment, String>)>;

fn empty_snapshot() -> Value {
    json!({"source":"pullpiri-qos-network-manager","policy":null,"flows":[],"error":null})
}

// One direction: registrations, observations and previous measurements in one synchronized state.
pub(crate) struct Lane {
    pub(crate) registrations: BTreeMap<String, ModelRegistration>,
    previous: Option<(Instant, BTreeMap<String, u64>)>,
    pub(crate) snapshot: Value,
    pub(crate) observation: Option<(ObservationBatch, Instant)>,
    pub(crate) version: u64,
    // Keep other flows on stable class identifiers when Models change.
    pub(crate) slots: BTreeMap<String, usize>,
    pub(crate) feedback: BTreeMap<String, DeliveryFeedback>,
    last_attach: Option<Instant>,
}

impl Lane {
    fn new() -> Self {
        Lane {
            registrations: BTreeMap::new(),
            previous: None,
            snapshot: empty_snapshot(),
            observation: None,
            version: 0,
            slots: BTreeMap::new(),
            feedback: BTreeMap::new(),
            last_attach: None,
        }
    }
    // Commit registration state only after the new kernel plan succeeds.
    pub(crate) fn register(&mut self, r: ModelRegistration) -> Result<(), String> {
        if self.registrations.get(&r.model_id) == Some(&r) {
            return Ok(());
        }
        if self.registrations.contains_key(&r.model_id) {
            return Err("Use remove before changing an existing registration".into());
        }
        let mut next = self.registrations.clone();
        next.insert(r.model_id.clone(), r);
        let slots = level_slots(&next, &self.slots)?;
        let plan = apply(&next, None, &slots, &BTreeMap::new(), None)?;
        self.slots = slots;
        self.observation = None;
        self.feedback.clear();
        self.registrations = next;
        self.previous = None;
        self.snapshot =
            json!({"source":"pullpiri-qos-network-manager","policy":plan,"flows":[],"error":null});
        Ok(())
    }
    // Remove only the terminated Model and redistribute capacity to surviving applications.
    pub(crate) fn remove(&mut self, id: &str) -> Result<(), String> {
        let Some(old) = self.registrations.get(id).cloned() else {
            return Ok(());
        };
        let mut next = self.registrations.clone();
        next.remove(id);
        let (d, h) = (old.device().to_string(), old.handle());
        tc::authorize(&old)?;
        let major = u16::from_str_radix(h, 16).map_err(|e| e.to_string())?;
        if !netlink::has_htb_root(&d, major)? {
            return Err("Owned queue disappeared; refusing destructive cleanup".into());
        }
        let slots = level_slots(&next, &self.slots)?;
        let mut observation = self.observation.clone();
        if let Some((batch, _)) = &mut observation {
            batch.applications.retain(|a| a.model_id != id);
        }
        // Releasing must not depend on a live observation reporter (it stops before Models are terminated).
        if observation
            .as_ref()
            .is_some_and(|(b, at)| !b.paused && at.elapsed().as_secs_f64() > 5.0)
        {
            observation = None;
        }
        let plan = if next.is_empty() {
            netlink::del_qdisc(&d, "root", &format!("{h}:"))?;
            borrowing::release(&d);
            if !bpf::release(&old)? && old.direction == Direction::Uplink {
                tc::uplink_classifiers(&old, &[])?;
            }
            observation = None;
            json!({"allocations":[]})
        } else {
            // Releasing must not depend on a live observation: reuse the last applied budget (or the 1 Mbps floor).
            let budget = capacity_budget(&old).unwrap_or_else(|_| {
                self.snapshot["policy"]["budgetMbps"]
                    .as_u64()
                    .map_or(1, |b| b as u32)
            });
            let plan = apply(
                &next,
                observation.as_ref(),
                &slots,
                &self.feedback,
                Some(budget),
            )?;
            // Slots are compacted by level; the last previously used class becomes free. Deleting the class
            // also releases its leaf qdisc in the kernel, so there is no separate qdisc step that could fail on a
            // half-applied class (class without its fq_codel leaf). The class list is read first, so a class
            // that is already gone is not an error and the registration is still released.
            let freed = next.len();
            let class = format!("{h}:{:x}", freed + 1);
            if netlink::class_json(&d)?
                .iter()
                .any(|c| c["classId"] == class)
            {
                netlink::del_class(&d, &format!("{h}:{:x}", netlink::HTB_PARENT_MINOR), &class)?;
            }
            plan
        };
        self.observation = observation;
        self.slots = slots;
        self.feedback.remove(id);
        self.registrations = next;
        self.previous = None;
        self.snapshot =
            json!({"source":"pullpiri-qos-network-manager","policy":plan,"flows":[],"error":null});
        Ok(())
    }
    // Models whose WAN attachment is due for a recheck; the caller queries Podman outside the lock.
    fn attachments_due(&mut self) -> Vec<ModelRequirements> {
        if self.registrations.is_empty()
            || self
                .last_attach
                .is_some_and(|t| t.elapsed().as_secs_f64() < 2.0)
        {
            return Vec::new();
        }
        self.last_attach = Some(Instant::now());
        self.registrations
            .values()
            .map(|r| r.requirements.clone())
            .collect()
    }
    // Restarts change Model WAN IPs and recreated containers lose the attachment: refresh the kernel plan on change.
    fn apply_attachments(
        &mut self,
        results: Vec<(String, Result<wan::Attachment, String>)>,
    ) -> Result<(), String> {
        let mut changed = false;
        for (id, result) in results {
            let Some(r) = self.registrations.get_mut(&id) else {
                continue;
            };
            // A Model being terminated may already be gone; RemoveModel cleans it up.
            let a = match result {
                Ok(a) => a,
                Err(e) if e.contains("not found") => continue,
                Err(e) => return Err(e),
            };
            let ip: Ipv4Addr = a.ip.parse().map_err(|_| "Invalid Model WAN IP")?;
            if ip != r.ip || a.bridge != r.bridge {
                r.ip = ip;
                r.bridge = a.bridge;
                changed = true;
            }
        }
        if changed {
            self.previous = None;
            self.snapshot["policy"] = apply(
                &self.registrations,
                self.observation.as_ref(),
                &self.slots,
                &self.feedback,
                None,
            )?;
        }
        Ok(())
    }
    // Reconcile capacity changes and measure throughput from kernel byte-counter deltas.
    fn tick(&mut self) -> Result<(), String> {
        if self.registrations.is_empty() {
            return Ok(());
        }
        let Some(r) = self.registrations.values().next().cloned() else {
            return Ok(());
        };
        let budget = capacity_budget(&r)?;
        if self.observation.as_ref().is_some_and(|(b, at)| {
            tc::has_deadline(&self.registrations) && !b.paused && at.elapsed().as_secs_f64() > 5.0
        }) {
            return Err("Application observation expired; last verified settings retained".into());
        }
        if self.snapshot["policy"]["budgetMbps"].as_u64() != Some(u64::from(budget)) {
            self.snapshot["policy"] = apply(
                &self.registrations,
                self.observation.as_ref(),
                &self.slots,
                &self.feedback,
                None,
            )?;
            self.version += 1;
            self.snapshot["policy"]["planVersion"] = json!(self.version);
        }
        tc::authorize(&r)?;
        let h = r.handle();
        let stats = netlink::class_stats(r.device())?;
        let counters: BTreeMap<String, u64> =
            stats.iter().map(|(k, v)| (k.clone(), v.bytes)).collect();
        let now = Instant::now();
        let mut flows = Vec::new();
        for r in self.registrations.values() {
            let class = format!("{h}:{:x}", 1 + self.slots[&r.model_id]);
            let kernel = stats.get(&class);
            let bytes = *counters.get(&class).ok_or("Missing QoS class statistics")?;
            let throughput = if let Some((at, old)) = &self.previous {
                let last = *old.get(&class).ok_or("Previous class counter missing")?;
                if bytes < last {
                    return Err("Kernel counters reset".into());
                }
                Some((bytes - last) as f64 * 8.0 / now.duration_since(*at).as_secs_f64() / 1e6)
            } else {
                None
            };
            flows.push(json!({"model":r.model_id,"direction":r.direction,"wanIp":r.ip.to_string(),"level":r.qos.level,"bytes":bytes,"throughputMbps":throughput,
                "lended":kernel.map(|k|k.lended),"borrowed":kernel.map(|k|k.borrowed),
                "transmissionObserved":throughput.is_some_and(|v|v>0.0)}));
        }
        self.previous = Some((now, counters));
        // Idle capacity is lent only while the guaranteed classes stay calm; when a ceiling has to change
        // (lend more, or reclaim at once) the kernel plan is applied and read back again.
        if borrowing::observe(r.device(), &stats) {
            // Light path: change only the ceilings that moved. If it fails, the full plan is applied and
            // read back again, which also repairs a half-applied state.
            match tc::apply_ceil_updates(&r) {
                Ok(_) => {
                    self.snapshot["policy"]["borrowing"] = borrowing::summary(r.device());
                    if let Some(allocs) = self.snapshot["policy"]["allocations"].as_array_mut() {
                        for a in allocs {
                            if let Some(cid) = a["classId"].as_str() {
                                if let Some(ceil) = borrowing::ceil(r.device(), cid) {
                                    a["kernelCeilMbps"] = json!(ceil as f64 / 1000.0);
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    println!("QoS ceil update failed, applying the full plan: {e}");
                    self.snapshot["policy"] = apply(
                        &self.registrations,
                        self.observation.as_ref(),
                        &self.slots,
                        &self.feedback,
                        None,
                    )?;
                    self.snapshot["policy"]["planVersion"] = json!(self.version);
                }
            }
        }
        self.snapshot["flows"] = json!(flows);
        self.snapshot["measurementUnixMs"] = json!(std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_millis() as u64);
        self.snapshot["error"] = Value::Null;
        Ok(())
    }
}

// Downlink and Uplink are shaped independently (different devices, budgets and observations).
#[derive(Default)]
pub(crate) struct Manager {
    pub(crate) lanes: BTreeMap<Direction, Lane>,
}
impl Manager {
    pub(crate) fn lane(&mut self, direction: Direction) -> &mut Lane {
        self.lanes.entry(direction).or_insert_with(Lane::new)
    }
    /// Downlink stays at the top level (backward compatible); Uplink is reported under `uplink`.
    pub(crate) fn snapshot(&self) -> Value {
        let lane = |d: Direction| {
            self.lanes
                .get(&d)
                .map(|l| l.snapshot.clone())
                .unwrap_or_else(empty_snapshot)
        };
        let mut state = lane(Direction::Downlink);
        let uplink = lane(Direction::Uplink);
        if state["error"].is_null() && !uplink["error"].is_null() {
            state["error"] = uplink["error"].clone();
        }
        state["uplink"] = uplink;
        state
    }
}

// Collect actual statistics every 100 ms independently of Web playback.
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr: std::net::SocketAddr = std::env::var("PULLPIRI_QOS_LISTEN")
        .unwrap_or_else(|_| "127.0.0.1:50093".into())
        .parse()?;
    if !addr.ip().is_loopback() {
        return Err(
            "Only loopback binding supported until authenticated HPC transport is implemented"
                .into(),
        );
    }
    if !identifier(&std::env::var("PULLPIRI_QOS_NODE")?) {
        return Err("Invalid QoS node identity".into());
    }
    let manager = Arc::new(Mutex::new(Manager::default()));
    let worker = Arc::clone(&manager);
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(100));
        // Podman and nsenter calls run outside the lock so RPCs are never queued behind them.
        let due: Vec<(Direction, Vec<ModelRequirements>)> = match worker.lock() {
            Ok(mut s) => s
                .lanes
                .iter_mut()
                .map(|(d, l)| (*d, l.attachments_due()))
                .filter(|(_, v)| !v.is_empty())
                .collect(),
            Err(_) => continue,
        };
        let mut attached: Vec<(Direction, AttachResults)> = due
            .into_iter()
            .map(|(d, regs)| {
                (
                    d,
                    regs.into_iter()
                        .map(|r| {
                            let result = wan::attach(&r, false);
                            (r.model_id.clone(), result)
                        })
                        .collect(),
                )
            })
            .collect();
        if let Ok(mut s) = worker.lock() {
            for (d, lane) in s.lanes.iter_mut() {
                let mut outcome = Ok(());
                if let Some(pos) = attached.iter().position(|(x, _)| x == d) {
                    let (_, results) = attached.swap_remove(pos);
                    outcome = lane.apply_attachments(results);
                }
                if let Err(e) = outcome.and_then(|_| lane.tick()) {
                    lane.previous = None;
                    lane.snapshot["flows"] = json!([]);
                    lane.snapshot["error"] = json!(e);
                    lane.snapshot["policy"]["verified"] = json!(false);
                    lane.snapshot["policy"]["settingsVerified"] = json!(false);
                }
            }
        }
    });
    tonic::transport::Server::builder()
        .add_service(QosNetworkConnectionServer::new(rpc::Service(manager)))
        .serve(addr)
        .await?;
    Ok(())
}
