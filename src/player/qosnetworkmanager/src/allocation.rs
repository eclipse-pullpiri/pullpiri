/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Level-ordered bandwidth allocator used by the QoS Manager and the preview tool.
//! Use configured or observed capacity, never shaped throughput, as the budget.
use common::spec::artifact::network::qos::types::{ModelQos, QosLevel};
use serde::Serialize;
use std::collections::BTreeSet;

pub const PACKET_OVERHEAD_ALLOWANCE: f64 = 0.06; // Reserve bounded idle capacity for packet headers, not guaranteed loss compensation.

// Accept externally reported activity and offered demand, not shaped throughput.
#[derive(Clone, Debug)]
pub struct BandwidthRequest {
    pub model: String,
    pub qos: Option<ModelQos>,
    pub active: bool,
    /// Treat unknown demand as saturated instead of inferring it from receive throughput.
    pub demand_mbps: Option<f64>,
}

// Report declared minima, actual reservations, and unmet demand separately.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BandwidthAllocation {
    pub model: String,
    pub level: QosLevel,
    pub active: bool,
    pub min_bandwidth_mbps: u32,
    pub demand_mbps: Option<f64>,
    pub effective_minimum_mbps: f64,
    pub unused_minimum_mbps: f64,
    pub reserved_minimum_mbps: f64,
    pub allocated_mbps: f64,
    pub unmet_minimum_mbps: f64,
}

// Return allocation totals and unused capacity for budget accounting.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BandwidthPlan {
    pub budget_mbps: u32,
    pub allocated_mbps: f64,
    pub unallocated_mbps: f64,
    pub degraded: bool,
    pub allocations: Vec<BandwidthAllocation>,
}

// Use integer kbit/s and largest remainders with Model-name tie breaking.
fn distribute(amount: u64, entries: &[(usize, u64)], names: &[BandwidthRequest], out: &mut [u64]) {
    let total: u128 = entries.iter().map(|(_, weight)| u128::from(*weight)).sum();
    if total == 0 {
        return;
    }
    let mut used = 0;
    let mut remainders = Vec::new();
    for &(index, weight) in entries {
        let numerator = u128::from(amount) * u128::from(weight);
        let share = (numerator / total) as u64;
        out[index] += share;
        used += share;
        remainders.push((index, numerator % total));
    }
    remainders.sort_by(|(a, ar), (b, br)| {
        br.cmp(ar)
            .then_with(|| names[*a].model.cmp(&names[*b].model))
    });
    for &(index, _) in remainders.iter().take((amount - used) as usize) {
        out[index] += 1;
    }
}

/// Satisfy a higher level completely before passing capacity to the next level.
/// Reserve minima within each level and share shortages proportionally.
/// Use caller-reported offered demand to avoid starving previously limited applications.
/// Return scheduler targets, not a physical throughput guarantee.
pub fn allocate(budget_mbps: u32, requests: &[BandwidthRequest]) -> Result<BandwidthPlan, String> {
    let mut names = BTreeSet::new();
    for r in requests {
        if r.model.trim().is_empty() || !names.insert(r.model.as_str()) {
            return Err("Model names must be nonempty and unique within a network budget".into());
        }
        if let Some(qos) = &r.qos {
            qos.validate()?;
        }
        if r.demand_mbps
            .is_some_and(|d| !d.is_finite() || !(0.0..=1_000_000.0).contains(&d))
        {
            return Err("Demand must be finite and 0..1000000 Mbps".into());
        }
    }
    // Omitted QoS must not demote a Model below BestEffort.
    let level = |r: &BandwidthRequest| r.qos.as_ref().map_or(QosLevel::BestEffort, |q| q.level);
    let minimum = |r: &BandwidthRequest| r.qos.as_ref().map_or(0, |q| q.min_bandwidth_mbps);
    let mut remaining = u64::from(budget_mbps) * 1000;
    let caps: Vec<u64> = requests
        .iter()
        .map(|r| {
            if !r.active {
                0
            } else {
                r.demand_mbps
                    .map_or(u64::from(budget_mbps.max(minimum(r))) * 1000, |d| {
                        (d * 1000.0).floor() as u64
                    })
            }
        })
        .collect();
    let mut reserved = vec![0; requests.len()];
    let mut allocated = vec![0; requests.len()];
    // Never reserve a lower-level minimum ahead of higher-level demand.
    for rank in 0..4 {
        let entries: Vec<_> = requests
            .iter()
            .enumerate()
            .filter(|(_, r)| r.active && level(r).rank() == rank)
            .map(|(i, r)| (i, (u64::from(minimum(r)) * 1000).min(caps[i])))
            .collect();
        let required: u128 = entries.iter().map(|(_, n)| u128::from(*n)).sum();
        let available = u128::from(remaining).min(required) as u64;
        distribute(available, &entries, requests, &mut reserved);
        remaining -= available;
        for &(i, _) in &entries {
            allocated[i] = reserved[i];
        }
        // Fill the current level before considering lower priorities.
        let eligible: Vec<_> = requests
            .iter()
            .enumerate()
            .filter(|(i, r)| r.active && level(r).rank() == rank && allocated[*i] < caps[*i])
            .map(|(i, _)| (i, caps[i] - allocated[i]))
            .collect();
        let wanted: u128 = eligible.iter().map(|(_, demand)| u128::from(*demand)).sum();
        let available = u128::from(remaining).min(wanted) as u64;
        let mut shares = vec![0; requests.len()];
        distribute(available, &eligible, requests, &mut shares);
        for &(i, _) in &eligible {
            allocated[i] += shares[i];
        }
        remaining -= available;
    }
    // Distinguish unused reservations from capacity-related minimum shortfalls.
    let allocations: Vec<_> = requests
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let declared = u64::from(minimum(r)) * 1000;
            let required = if r.active { declared.min(caps[i]) } else { 0 };
            BandwidthAllocation {
                model: r.model.clone(),
                level: level(r),
                active: r.active,
                demand_mbps: r.demand_mbps,
                effective_minimum_mbps: required as f64 / 1000.0,
                unused_minimum_mbps: declared.saturating_sub(required) as f64 / 1000.0,
                min_bandwidth_mbps: minimum(r),
                reserved_minimum_mbps: reserved[i] as f64 / 1000.0,
                allocated_mbps: allocated[i] as f64 / 1000.0,
                unmet_minimum_mbps: required.saturating_sub(allocated[i]) as f64 / 1000.0,
            }
        })
        .collect();
    Ok(BandwidthPlan {
        budget_mbps,
        allocated_mbps: budget_mbps as f64 - remaining as f64 / 1000.0,
        unallocated_mbps: remaining as f64 / 1000.0,
        degraded: allocations.iter().any(|a| a.unmet_minimum_mbps > 0.0),
        allocations,
    })
}

// Test priority, reservations, idle redistribution, and budget conservation.
#[cfg(test)]
mod tests {
    use super::*;
    fn request(name: &str, level: QosLevel, minimum: u32) -> BandwidthRequest {
        // Keep allocation tests independent of download observations.
        BandwidthRequest {
            model: name.into(),
            qos: Some(ModelQos {
                level,
                min_bandwidth_mbps: minimum,
                target_bandwidth_mbps: None,
                target_bytes: None,
            }),
            active: true,
            demand_mbps: None,
        }
    }
    #[test]
    fn level_only_yaml_has_no_reservation() {
        for level in ["Emergency", "Realtime", "Deadline", "BestEffort"] {
            let qos: ModelQos = serde_yaml::from_str(&format!("level: {level}")).unwrap();
            assert_eq!(qos.min_bandwidth_mbps, 0);
            assert_eq!(qos.target_bandwidth_mbps, None);
        }
    }
    #[test]
    fn level_only_demand_follows_priority_at_each_capacity() {
        let mut r = [
            request("location", QosLevel::Emergency, 0),
            request("video", QosLevel::Realtime, 0),
            request("videostream", QosLevel::BestEffort, 0),
        ];
        for (entry, demand) in r.iter_mut().zip([10.0, 5.0, 35.0]) {
            entry.demand_mbps = Some(demand);
        }
        for (budget, expected) in [
            (50, [10.0, 5.0, 35.0]),
            (35, [10.0, 5.0, 20.0]),
            (12, [10.0, 2.0, 0.0]),
            (10, [10.0, 0.0, 0.0]),
            (8, [8.0, 0.0, 0.0]),
            (50, [10.0, 5.0, 35.0]),
        ] {
            let plan = allocate(budget, &r).unwrap();
            assert_eq!(
                plan.allocations
                    .iter()
                    .map(|a| a.allocated_mbps)
                    .collect::<Vec<_>>(),
                expected
            );
        }
        r[2].qos.as_mut().unwrap().min_bandwidth_mbps = 4;
        let plan = allocate(12, &r).unwrap();
        assert_eq!(
            plan.allocations
                .iter()
                .map(|a| a.allocated_mbps)
                .collect::<Vec<_>>(),
            [10.0, 2.0, 0.0]
        );
        r[0].qos.as_mut().unwrap().min_bandwidth_mbps = 10;
        let plan = allocate(12, &r).unwrap();
        assert_eq!(
            plan.allocations
                .iter()
                .map(|a| a.allocated_mbps)
                .collect::<Vec<_>>(),
            [10.0, 2.0, 0.0]
        );
        assert!(plan.degraded);
    }
    #[test]
    fn unreserved_peers_share_in_proportion_to_demand() {
        let mut r = [
            request("a", QosLevel::Emergency, 0),
            request("b", QosLevel::Emergency, 0),
        ];
        r[0].demand_mbps = Some(10.0);
        r[1].demand_mbps = Some(30.0);
        let plan = allocate(10, &r).unwrap();
        assert_eq!(plan.allocations[0].allocated_mbps, 2.5);
        assert_eq!(plan.allocations[1].allocated_mbps, 7.5);
    }
    #[test]
    fn lower_minima_never_preempt_higher_demand_at_any_level() {
        let mut r = [
            request("e", QosLevel::Emergency, 0),
            request("r", QosLevel::Realtime, 9),
            request("d", QosLevel::Deadline, 9),
            request("b", QosLevel::BestEffort, 9),
        ];
        for entry in &mut r {
            entry.demand_mbps = Some(10.0);
        }
        for budget in 0..=45 {
            let plan = allocate(budget, &r).unwrap();
            for (i, a) in plan.allocations.iter().enumerate() {
                assert_eq!(
                    a.allocated_mbps,
                    (f64::from(budget) - i as f64 * 10.0).clamp(0.0, 10.0)
                );
                assert!(a.reserved_minimum_mbps <= a.allocated_mbps);
            }
            assert!(plan.allocated_mbps <= f64::from(budget));
        }
        r[2].active = false;
        let without = allocate(12, &r).unwrap();
        r[2].active = true;
        let with = allocate(12, &r).unwrap();
        for i in 0..2 {
            assert_eq!(
                without.allocations[i].allocated_mbps,
                with.allocations[i].allocated_mbps
            );
        }
    }
    #[test]
    fn unknown_higher_demand_is_saturated_not_limited_to_its_minimum() {
        let r = [
            request("e", QosLevel::Emergency, 2),
            request("b", QosLevel::BestEffort, 8),
        ];
        let plan = allocate(10, &r).unwrap();
        assert_eq!(plan.allocations[0].allocated_mbps, 10.0);
        assert_eq!(plan.allocations[0].reserved_minimum_mbps, 2.0);
        assert_eq!(plan.allocations[1].allocated_mbps, 0.0);
        assert_eq!(plan.allocations[1].unmet_minimum_mbps, 8.0);
    }
    #[test]
    fn deadline_never_takes_higher_demand_even_with_peer_reservations() {
        let mut r = [
            request("e", QosLevel::Emergency, 0),
            request("r", QosLevel::Realtime, 0),
            request("d", QosLevel::Deadline, 80),
            request("b", QosLevel::BestEffort, 30),
        ];
        for (entry, demand) in r.iter_mut().zip([3.0, 5.0, 80.0, 30.0]) {
            entry.demand_mbps = Some(demand);
        }
        for (budget, expected) in [
            (4, [3.0, 1.0, 0.0, 0.0]),
            (8, [3.0, 5.0, 0.0, 0.0]),
            (20, [3.0, 5.0, 12.0, 0.0]),
        ] {
            let plan = allocate(budget, &r).unwrap();
            assert_eq!(
                plan.allocations
                    .iter()
                    .map(|a| a.allocated_mbps)
                    .collect::<Vec<_>>(),
                expected
            );
        }
        r[2].qos.as_mut().unwrap().min_bandwidth_mbps = 0;
        r[2].demand_mbps = Some(7.0); // Serve Deadline demand before BestEffort even when BestEffort declares a minimum.
        let plan = allocate(20, &r).unwrap();
        assert_eq!(
            plan.allocations
                .iter()
                .map(|a| a.allocated_mbps)
                .collect::<Vec<_>>(),
            [3.0, 5.0, 7.0, 5.0]
        );
        r[2].demand_mbps = Some(0.0);
        assert_eq!(
            allocate(20, &r).unwrap().allocations[3].allocated_mbps,
            12.0
        );
    }
    #[test]
    fn model_target_bandwidth_round_trips_for_policy_approval() {
        let json = r#"{"level":"Emergency","minBandwidthMbps":3,"targetBandwidthMbps":3}"#;
        let qos: ModelQos = serde_json::from_str(json).unwrap();
        assert_eq!(qos.target_bandwidth_mbps, Some(3));
        assert_eq!(
            serde_json::from_str::<ModelQos>(&serde_json::to_string(&qos).unwrap()).unwrap(),
            qos
        );
    }
    #[test]
    fn priorities_preempt_lower_minima_and_report_shortfall() {
        let mut r = [
            request("ad", QosLevel::Emergency, 20),
            request("rt", QosLevel::Realtime, 15),
            request("ivi", QosLevel::BestEffort, 0),
        ];
        r[0].demand_mbps = Some(20.0);
        let p = allocate(30, &r).unwrap();
        assert_eq!(
            p.allocations
                .iter()
                .map(|a| a.allocated_mbps)
                .collect::<Vec<_>>(),
            vec![20.0, 10.0, 0.0]
        );
        assert!(p.degraded);
        assert_eq!(p.allocations[1].unmet_minimum_mbps, 5.0);
        assert_eq!(
            allocate(10, &r).unwrap().allocations[0].allocated_mbps,
            10.0
        );
    }
    #[test]
    fn same_level_shortfall_is_proportional() {
        let p = allocate(
            10,
            &[
                request("a", QosLevel::Emergency, 10),
                request("b", QosLevel::Emergency, 30),
            ],
        )
        .unwrap();
        assert_eq!(p.allocations[0].allocated_mbps, 2.5);
        assert_eq!(p.allocations[1].allocated_mbps, 7.5);
    }
    #[test]
    fn surplus_follows_priority_and_inactive_models_release_budget() {
        let mut r = [
            request("a", QosLevel::Emergency, 20),
            request("b", QosLevel::BestEffort, 0),
        ];
        let p = allocate(29, &r).unwrap();
        assert_eq!(p.allocations[0].allocated_mbps, 29.0);
        assert_eq!(p.allocations[1].allocated_mbps, 0.0);
        r[0].active = false;
        let p = allocate(29, &r).unwrap();
        assert_eq!(p.allocations[0].allocated_mbps, 0.0);
        assert_eq!(p.allocations[1].allocated_mbps, 29.0);
        assert!(!p.degraded);
    }
    #[test]
    fn omitted_qos_is_best_effort_and_empty_budget_is_explicit() {
        let r = [BandwidthRequest {
            model: "legacy".into(),
            qos: None,
            active: true,
            demand_mbps: None,
        }];
        assert_eq!(
            allocate(10, &r).unwrap().allocations[0].level,
            QosLevel::BestEffort
        );
        // Omitted QoS shares the BestEffort level equally with explicit BestEffort.
        let mut mixed = [
            BandwidthRequest {
                model: "legacy".into(),
                qos: None,
                active: true,
                demand_mbps: Some(10.0),
            },
            request("besteffort", QosLevel::BestEffort, 0),
            request("realtime", QosLevel::Realtime, 0),
        ];
        mixed[1].demand_mbps = Some(10.0);
        mixed[2].demand_mbps = Some(8.0);
        let plan = allocate(20, &mixed).unwrap();
        assert_eq!(
            plan.allocations
                .iter()
                .map(|a| a.allocated_mbps)
                .collect::<Vec<_>>(),
            [6.0, 6.0, 8.0]
        );
        assert_eq!(allocate(0, &r).unwrap().allocated_mbps, 0.0);
        assert_eq!(allocate(10, &[]).unwrap().unallocated_mbps, 10.0);
    }
    #[test]
    fn malformed_requirements_and_duplicates_are_rejected() {
        for yaml in [
            "level: Emergency\nminBandwidthMbps: 1000001",
            "level: Realtime\nminBandwidthMbps: -1",
            "level: Unknown",
            "level: None",
            "level: BestEffort\nextra: 1",
            "level: Emergency\nminBandwidthMbps: 1.5",
        ] {
            assert!(serde_yaml::from_str::<ModelQos>(yaml).is_err(), "{yaml}");
        }
        let r = request("same", QosLevel::Emergency, 10);
        assert!(allocate(10, &[r.clone(), r]).is_err());
    }
    #[test]
    fn rounding_is_deterministic_and_conserves_budget() {
        let r = [
            request("c", QosLevel::Realtime, 1),
            request("a", QosLevel::Realtime, 1),
            request("b", QosLevel::Realtime, 1),
        ];
        for budget in 0..100 {
            let p = allocate(budget, &r).unwrap();
            let sum: i64 = p
                .allocations
                .iter()
                .map(|a| (a.allocated_mbps * 1000.0).round() as i64)
                .sum();
            assert_eq!(sum, i64::from(budget) * 1000);
        }
        assert_eq!(
            allocate(1, &r).unwrap().allocations[1].allocated_mbps,
            0.334
        );
    }

    #[test]
    fn low_emergency_demand_releases_nineteen_mbps_without_shortfall() {
        let mut r = [
            request("emergency", QosLevel::Emergency, 20),
            request("realtime", QosLevel::Realtime, 15),
            request("best", QosLevel::BestEffort, 0),
        ];
        r[0].demand_mbps = Some(1.0);
        let p = allocate(30, &r).unwrap();
        assert_eq!(p.allocations[0].allocated_mbps, 1.0);
        assert_eq!(p.allocations[0].unused_minimum_mbps, 19.0);
        assert_eq!(p.allocations[1].allocated_mbps, 29.0);
        assert_eq!(p.allocations[2].allocated_mbps, 0.0);
        assert!(!p.degraded);
        r[0].demand_mbps = Some(20.0);
        let p = allocate(30, &r).unwrap();
        assert_eq!(p.allocations[0].allocated_mbps, 20.0);
        assert_eq!(p.allocations[1].allocated_mbps, 10.0);
        assert!(p.degraded);
    }

    #[test]
    fn unused_surplus_is_redistributed_or_left_unallocated() {
        let mut r = [
            request("a", QosLevel::Emergency, 20),
            request("b", QosLevel::Realtime, 15),
            request("c", QosLevel::BestEffort, 0),
        ];
        r[0].demand_mbps = Some(1.0);
        r[1].demand_mbps = Some(2.0);
        assert_eq!(
            allocate(30, &r).unwrap().allocations[2].allocated_mbps,
            27.0
        );
        r[2].demand_mbps = Some(3.0);
        let p = allocate(30, &r).unwrap();
        assert_eq!(p.allocated_mbps, 6.0);
        assert_eq!(p.unallocated_mbps, 24.0);
        assert!(!p.degraded);
        r[0].demand_mbps = Some(0.0);
        assert_eq!(allocate(30, &r).unwrap().allocations[0].allocated_mbps, 0.0);
    }

    #[test]
    fn demand_validation_and_fractional_caps_conserve_capacity() {
        let mut r = [
            request("a", QosLevel::Emergency, 20),
            request("b", QosLevel::BestEffort, 0),
        ];
        for invalid in [f64::NAN, f64::INFINITY, -1.0, 1_000_001.0] {
            r[0].demand_mbps = Some(invalid);
            assert!(allocate(30, &r).is_err());
        }
        for budget in 0..40 {
            for demand in 0..100 {
                r[0].demand_mbps = Some(demand as f64 / 10.0);
                r[1].demand_mbps = Some(0.333);
                let p = allocate(budget, &r).unwrap();
                assert!(p.allocations[0].allocated_mbps <= r[0].demand_mbps.unwrap() + 1e-9);
                assert!(p.allocations[1].allocated_mbps <= 0.333);
                assert!((p.allocated_mbps + p.unallocated_mbps - budget as f64).abs() < 1e-9);
            }
        }
    }
}
