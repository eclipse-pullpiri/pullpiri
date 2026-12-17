/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Compute Deadline rates from raw application observations without simulator configuration.
use crate::allocation::{BandwidthRequest, PACKET_OVERHEAD_ALLOWANCE};
use common::spec::artifact::network::qos::types::{Direction, QosLevel};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// Accept offered demand and progress for approved Model identifiers.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApplicationObservation {
    pub model_id: String,
    pub offered_mbps: f64,
    /// Bytes delivered to the application (received for Downlink, sent for Uplink).
    #[serde(alias = "receivedBytes")]
    pub delivered_bytes: u64,
    pub seconds_left: f64,
}

// Report every registered Model in one consistent observation cycle.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ObservationBatch {
    /// WAN direction these observations belong to (Uplink reports delivered upload bytes).
    #[serde(default)]
    pub direction: Direction,
    pub sequence: u64,
    pub observed_unix_ms: u64,
    pub paused: bool,
    pub applications: Vec<ApplicationObservation>,
}

// Keep computed targets separate from offered demand and measured throughput.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeadlineDetail {
    pub remaining_bytes: u64,
    pub seconds_left: f64,
    pub required_mbps: f64,
    pub complete: bool,
    pub control_mbps: f64,
    pub recent_goodput_mbps: Option<f64>,
    pub delivery_efficiency: f64,
    pub at_risk: bool,
}

// Per-Model delivery feedback / bounded efficiency estimate.
#[derive(Clone, Debug, Default)]
pub struct DeliveryFeedback {
    pub recent_goodput_mbps: Option<f64>,
    pub efficiency: Option<f64>,
    previous: Option<(u64, u64)>,
}

impl DeliveryFeedback {
    pub fn observe(&mut self, received: u64, timestamp_ms: u64, paused: bool, allocated_mbps: f64) {
        if paused {
            self.previous = None;
            return;
        }
        if let Some((at, bytes)) = self.previous {
            let seconds = timestamp_ms.saturating_sub(at) as f64 / 1000.0;
            if received < bytes || seconds > 5.0 {
                self.previous = Some((timestamp_ms, received));
                self.efficiency = None;
                self.recent_goodput_mbps = None;
                return;
            }
            if seconds < 1.0 {
                return;
            }
            let goodput = (received - bytes) as f64 * 8.0 / seconds / 1_000_000.0;
            let alpha = 1.0 - (-seconds / 3.0).exp();
            self.recent_goodput_mbps = Some(
                self.recent_goodput_mbps
                    .map_or(goodput, |old| old + alpha * (goodput - old)),
            );
            if allocated_mbps >= 0.1 {
                let measured = (goodput / allocated_mbps).clamp(0.5, 1.0);
                let old = self.efficiency.unwrap_or(1.0);
                self.efficiency = Some((old + alpha * (measured - old)).clamp(0.5, 1.0));
            }
        }
        self.previous = Some((timestamp_ms, received));
    }
}

// Reject stale timestamps and invalid observations at the execution boundary.
impl ObservationBatch {
    pub fn validate(&self, now_ms: u64) -> Result<(), String> {
        if self.sequence == 0
            || self.applications.is_empty()
            || self.applications.len() > 64
            || self.observed_unix_ms > now_ms.saturating_add(1000)
            || now_ms.saturating_sub(self.observed_unix_ms) > 5000
        {
            return Err("Invalid or stale observation batch".into());
        }
        let mut names = std::collections::BTreeSet::new();
        for a in &self.applications {
            if !common::spec::artifact::network::qos::binding::identifier(&a.model_id)
                || !names.insert(&a.model_id)
                || !a.offered_mbps.is_finite()
                || !(0.0..=1_000_000.0).contains(&a.offered_mbps)
                || !a.seconds_left.is_finite()
                || !(0.0..=86400.0).contains(&a.seconds_left)
            {
                return Err("Invalid or duplicate application observation".into());
            }
        }
        Ok(())
    }
}

// Recompute required rates and acceleration from the current capacity.
#[cfg(test)]
pub fn reconcile(
    budget: u32,
    requests: &mut [BandwidthRequest],
    batch: &ObservationBatch,
    elapsed: f64,
) -> Result<BTreeMap<String, DeadlineDetail>, String> {
    reconcile_with_feedback(budget, requests, batch, elapsed, &BTreeMap::new())
}

pub fn reconcile_with_feedback(
    budget: u32,
    requests: &mut [BandwidthRequest],
    batch: &ObservationBatch,
    elapsed: f64,
    feedback: &BTreeMap<String, DeliveryFeedback>,
) -> Result<BTreeMap<String, DeadlineDetail>, String> {
    let mut details = BTreeMap::new();
    let mut caps = BTreeMap::new();
    for r in requests.iter_mut() {
        let qos = r.qos.as_ref().ok_or("Registered Model has no QoS")?;
        // Only Deadline Models need application observations; others keep their declared target demand.
        let Some(a) = batch.applications.iter().find(|a| a.model_id == r.model) else {
            if qos.level == QosLevel::Deadline {
                return Err("Observation batch must cover every Deadline Model".into());
            }
            continue;
        };
        let cap = a
            .offered_mbps
            .min(qos.target_bandwidth_mbps.map_or(a.offered_mbps, f64::from));
        let remaining = qos
            .target_bytes
            .map(|total| total.saturating_sub(a.delivered_bytes));
        if let Some(total) = qos.target_bytes {
            if a.delivered_bytes > total {
                return Err("Received bytes exceed approved download target".into());
            }
        }
        r.demand_mbps = Some(if remaining == Some(0) { 0.0 } else { cap });
        if qos.level != QosLevel::Deadline {
            continue;
        }
        let remaining = remaining.ok_or("Deadline Model requires downloadTargetBytes")?;
        let seconds = (a.seconds_left - if batch.paused { 0.0 } else { elapsed }).max(0.0);
        let needed = remaining as f64 * 8.0 / seconds.max(0.5) / 1_000_000.0;
        let delivery = feedback.get(&r.model);
        let efficiency = delivery.and_then(|f| f.efficiency).unwrap_or(1.0);
        let control = needed / efficiency;
        r.demand_mbps = Some(if remaining == 0 {
            0.0
        } else {
            cap.min(control.max(f64::from(qos.min_bandwidth_mbps)))
        });
        caps.insert(r.model.clone(), cap);
        details.insert(
            r.model.clone(),
            DeadlineDetail {
                remaining_bytes: remaining,
                seconds_left: seconds,
                required_mbps: needed,
                complete: remaining == 0,
                control_mbps: control,
                recent_goodput_mbps: delivery.and_then(|f| f.recent_goodput_mbps),
                delivery_efficiency: efficiency,
                at_risk: false,
            },
        );
    }
    // Optional acceleration must leave packet-accounting headroom for every application's payload demand.
    let payload_budget = f64::from(budget) / (1.0 + PACKET_OVERHEAD_ALLOWANCE);
    let mut spare = (payload_budget
        - requests
            .iter()
            .map(|r| r.demand_mbps.unwrap_or(0.0))
            .sum::<f64>())
    .max(0.0);
    loop {
        let pending: Vec<usize> = requests
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                details.get(&r.model).is_some_and(|d| !d.complete)
                    && r.demand_mbps.unwrap_or(0.0) < caps[&r.model]
            })
            .map(|(i, _)| i)
            .collect();
        if spare <= 0.001 || pending.is_empty() {
            break;
        }
        let share = spare / pending.len() as f64;
        let mut used = 0.0;
        for i in pending {
            let r = &mut requests[i];
            let grant = share.min(caps[&r.model] - r.demand_mbps.unwrap_or(0.0));
            r.demand_mbps = Some(r.demand_mbps.unwrap_or(0.0) + grant);
            used += grant;
        }
        if used <= 0.001 {
            break;
        }
        spare -= used;
    }
    // Round to kernel kbit/s precision to avoid redundant configuration changes.
    for r in requests {
        r.demand_mbps = r.demand_mbps.map(|d| (d * 1000.0).round() / 1000.0);
    }
    Ok(details)
}

// Do not carry previous acceleration forward as mandatory demand after capacity changes.
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delivery_feedback_compensates_shortfall_and_returns_best_effort_capacity() {
        let (mut requests, mut batch) = input();
        batch.applications[3].seconds_left = 250.0;
        let mut delivery = DeliveryFeedback::default();
        delivery.observe(0, 1000, false, 8.0);
        delivery.observe(1_500_000, 4000, false, 8.0);
        assert_eq!(delivery.recent_goodput_mbps, Some(4.0));
        let mut feedback = BTreeMap::from([("map".to_string(), delivery)]);
        let details = reconcile_with_feedback(40, &mut requests, &batch, 0.0, &feedback).unwrap();
        assert_eq!(details["map"].required_mbps, 8.0);
        assert!(details["map"].control_mbps > 8.0);
        let plan = crate::allocation::allocate(40, &requests).unwrap();
        assert_eq!(plan.allocations[0].allocated_mbps, 7.0);
        assert_eq!(plan.allocations[1].allocated_mbps, 15.0);
        let reduced_best_effort = plan.allocations[2].allocated_mbps;
        assert!(reduced_best_effort < 10.0 && reduced_best_effort > 0.0);
        feedback
            .get_mut("map")
            .unwrap()
            .observe(101_500_000, 7000, false, 10.0);
        reconcile_with_feedback(40, &mut requests, &batch, 0.0, &feedback).unwrap();
        assert!(
            crate::allocation::allocate(40, &requests)
                .unwrap()
                .allocations[2]
                .allocated_mbps
                > reduced_best_effort
        );
        batch.applications[3].delivered_bytes = 250_000_000;
        reconcile_with_feedback(40, &mut requests, &batch, 0.0, &feedback).unwrap();
        assert_eq!(requests[3].demand_mbps, Some(0.0));
    }

    #[test]
    fn only_deadline_models_must_be_observed() {
        let (mut requests, mut batch) = input();
        batch.applications.retain(|a| a.model_id == "map");
        let details = reconcile(40, &mut requests, &batch, 0.0).unwrap();
        assert!(details.contains_key("map"));
        // Omitted Models keep their declared target as demand.
        assert_eq!(requests[0].demand_mbps, None);
        batch.applications.clear();
        assert!(reconcile(40, &mut requests, &batch, 0.0).is_err());
    }

    #[test]
    fn feedback_excludes_pause_zero_allocation_and_stale_samples() {
        let mut feedback = DeliveryFeedback::default();
        feedback.observe(0, 1000, false, 0.0);
        feedback.observe(0, 2000, false, 0.0);
        assert!(feedback.efficiency.is_none());
        feedback.observe(0, 2500, true, 8.0);
        feedback.observe(0, 5000, false, 8.0);
        assert!(feedback.efficiency.is_none());
        feedback.observe(0, 6000, false, 8.0);
        assert!(feedback.efficiency.unwrap() >= 0.5);
        feedback.observe(0, 12000, false, 8.0);
        assert!(feedback.efficiency.is_none());
    }

    #[test]
    fn low_radio_shortfall_increases_recovery_target_without_preempting_higher_levels() {
        let (mut requests, mut batch) = input();
        batch.applications[3].seconds_left = 100.0;
        batch.applications[3].delivered_bytes = 50_000_000;
        let mut delivery = DeliveryFeedback::default();
        delivery.observe(0, 1000, false, 8.0);
        delivery.observe(0, 4000, false, 8.0);
        let feedback = BTreeMap::from([("map".to_string(), delivery)]);
        let low = reconcile_with_feedback(20, &mut requests, &batch, 0.0, &feedback).unwrap();
        assert_eq!(low["map"].required_mbps, 16.0);
        assert_eq!(
            crate::allocation::allocate(20, &requests)
                .unwrap()
                .allocations[3]
                .allocated_mbps,
            0.0
        );
        let high = reconcile_with_feedback(50, &mut requests, &batch, 0.0, &feedback).unwrap();
        assert!(high["map"].control_mbps > 16.0);
        let plan = crate::allocation::allocate(50, &requests).unwrap();
        assert!(plan.allocations[3].allocated_mbps > 16.0);
        assert!(plan.allocations[2].allocated_mbps > 0.0);
    }
    fn input() -> (Vec<BandwidthRequest>, ObservationBatch) {
        let requests: Vec<_> = [
            ("location", "Emergency", 7),
            ("video", "Realtime", 15),
            ("videostream", "BestEffort", 30),
            ("map", "Deadline", 80),
        ]
        .into_iter()
        .map(|(name, level, cap)| {
            let qos =
                serde_json::from_value(serde_json::json!({"level":level,"targetBandwidthMbps":cap,
                "downloadTargetBytes":if level=="Deadline" {Some(250000000u64)} else {None}}))
                .unwrap();
            BandwidthRequest {
                model: name.into(),
                qos: Some(qos),
                active: true,
                demand_mbps: None,
            }
        })
        .collect();
        let batch = ObservationBatch {
            direction: Default::default(),
            sequence: 1,
            observed_unix_ms: 1000,
            paused: false,
            applications: requests
                .iter()
                .map(|r| ApplicationObservation {
                    model_id: r.model.clone(),
                    offered_mbps: r.qos.as_ref().unwrap().target_bandwidth_mbps.unwrap() as f64,
                    delivered_bytes: 0,
                    seconds_left: 300.0,
                })
                .collect(),
        };
        (requests, batch)
    }
    #[test]
    fn capacity_changes_recompute_acceleration_without_starving_peers() {
        let (mut r, b) = input();
        for (budget, deadline) in [(98, 40.453), (60, 6.667), (98, 40.453), (100, 42.34)] {
            reconcile(budget, &mut r, &b, 0.0).unwrap();
            let plan = crate::allocation::allocate(budget, &r).unwrap();
            assert_eq!(plan.allocations[2].allocated_mbps, 30.0);
            assert_eq!(plan.allocations[3].allocated_mbps, deadline);
        }
    }
    #[test]
    fn deadline_required_rate_precedes_best_effort_minimum() {
        let (mut r, mut b) = input();
        r[2].qos.as_mut().unwrap().min_bandwidth_mbps = 30;
        b.applications[3].seconds_left = 250.0;
        let details = reconcile(40, &mut r, &b, 0.0).unwrap();
        assert_eq!(details["map"].required_mbps, 8.0);
        let plan = crate::allocation::allocate(40, &r).unwrap();
        assert_eq!(
            plan.allocations
                .iter()
                .map(|a| a.allocated_mbps)
                .collect::<Vec<_>>(),
            [7.0, 15.0, 10.0, 8.0]
        );
        b.applications[3].seconds_left = 125.0; // Increase the required rate as arrival approaches without preempting higher priorities.
        reconcile(40, &mut r, &b, 0.0).unwrap();
        let plan = crate::allocation::allocate(40, &r).unwrap();
        assert_eq!(
            plan.allocations
                .iter()
                .map(|a| a.allocated_mbps)
                .collect::<Vec<_>>(),
            [7.0, 15.0, 2.0, 16.0]
        );
    }
    #[test]
    fn pause_completion_and_actual_shortage_are_not_hidden() {
        let (mut r, mut b) = input();
        b.paused = true;
        assert!(
            (reconcile(20, &mut r, &b, 100.0).unwrap()["map"].required_mbps - 2000.0 / 300.0).abs()
                < 1e-9
        );
        assert_eq!(
            crate::allocation::allocate(20, &r).unwrap().allocations[2].allocated_mbps,
            0.0
        );
        b.applications[3].delivered_bytes = 250000000;
        assert!(reconcile(100, &mut r, &b, 0.0).unwrap()["map"].complete);
        assert_eq!(r[3].demand_mbps, Some(0.0));
    }
    #[test]
    fn rejects_stale_duplicate_nonfinite_and_excess_progress() {
        let (mut r, mut b) = input();
        assert!(b.validate(1000).is_ok());
        assert!(b.validate(7000).is_err());
        b.applications[3].delivered_bytes = 250000001;
        assert!(reconcile(100, &mut r, &b, 0.0).is_err());
        b.applications[0].offered_mbps = f64::NAN;
        assert!(b.validate(1000).is_err());
        b.applications[0].offered_mbps = 7.0;
        b.applications.push(b.applications[0].clone());
        assert!(b.validate(1000).is_err());
    }
}
