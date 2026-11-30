/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Preview Model QoS using the product allocator without changing workloads or the kernel.
use common::qos_levels::{allocate, BandwidthRequest};
use common::spec::artifact::Model;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};

// Accept explicit capacity, activity, and offered demand instead of guessing from throughput.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    budget_mbps: u32,
    yaml: String,
    #[serde(default)]
    inactive_models: Vec<String>,
    #[serde(default)]
    demands_mbps: BTreeMap<String, f64>,
}

// Bound input size and Model count for preview requests.
fn run() -> Result<(), String> {
    let mut raw = String::new();
    io::stdin().take(65537).read_to_string(&mut raw).map_err(|e| e.to_string())?;
    if raw.len() > 65536 { return Err("Preview input exceeds 64 KiB".into()); }
    let input: Input = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    if input.budget_mbps > 1_000_000 { return Err("Preview budget must be 0..1000000 Mbps".into()); }
    let inactive: BTreeSet<_> = input.inactive_models.iter().cloned().collect();
    let mut requests = Vec::new();
    // Use the product Model parser rather than accepting a separate preview schema.
    for document in serde_yaml::Deserializer::from_str(&input.yaml) {
        let model = Model::deserialize(document).map_err(|e| e.to_string())?;
        let value = serde_json::to_value(&model).map_err(|e| e.to_string())?;
        if value["kind"] != "Model" || value["apiVersion"] != "v1" {
            return Err("Preview accepts only apiVersion: v1, kind: Model documents".into());
        }
        let name = model.get_name();
        let demand = input.demands_mbps.get(&name).copied(); // Apply the same approved demand ceiling as the runtime.
        let cap = model.get_qos().and_then(|q| q.target_bandwidth_mbps).map(f64::from);
        if demand.is_some_and(|d| !d.is_finite() || !(0.0..=1_000_000.0).contains(&d)) {
            return Err("Demand must be finite and 0..1000000 Mbps".into());
        }
        requests.push(BandwidthRequest {
            demand_mbps: match (cap, demand) {
                (Some(cap), Some(demand)) => Some(cap.min(demand)),
                (cap, demand) => cap.or(demand),
            },
            active: !inactive.contains(&name), model: name, qos: model.get_qos().cloned(),
        });
        if requests.len() > 64 { return Err("Preview accepts at most 64 Models".into()); }
    }
    if requests.is_empty() { return Err("At least one Model is required".into()); }
    // Reject unknown inactive or demand Model names rather than ignoring typos.
    if inactive.iter().any(|name| !requests.iter().any(|r| &r.model == name)) {
        return Err("Inactive model name is not present in the YAML".into());
    }
    if input.demands_mbps.keys().any(|name| !requests.iter().any(|r| &r.model == name)) {
        return Err("Demand model name is not present in the YAML".into());
    }
    let plan = allocate(input.budget_mbps, &requests)?; // Mark shared-allocator output explicitly as a non-applied preview.
    println!("{}", serde_json::json!({"source":"rust-qos-level-planner", "preview":true,
        "kernelApplied":false, "demandSource":"user-supplied-offered-demand-not-measured-throughput",
        "allocationPolicy":"strict-priority; minimum reservations within each level only",
        "priorityOrder":["Emergency","Realtime","Deadline","BestEffort","None"],
        "plan":plan}));
    Ok(())
}

// Return failure status for invalid preview inputs.
fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
