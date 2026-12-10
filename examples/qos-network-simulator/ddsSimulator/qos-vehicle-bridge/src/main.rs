/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! QoS-side vehicle signal receiver. DDS reception is the unchanged FilterGateway
//! `VehicleManager` / `GenericTopicListener`; this binary only records the latest values.
use clap::Parser;
use filtergateway::vehicle::VehicleManager;
use filtergateway::DdsData;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;

const SPEED: &str = "VehicleSpeed";
const ETA: &str = "DestinationEta";

#[derive(Parser, Debug)]
#[command(about = "Receive VehicleSpeed and DestinationEta through Pullpiri VehicleManager")]
struct Args {
    #[arg(long)]
    run_id: String,
    #[arg(long, default_value_t = 100)]
    domain_id: i32,
    #[arg(long)]
    seconds: f64,
    #[arg(long)]
    pause_file: PathBuf,
    #[arg(long)]
    counter_file: PathBuf,
}

#[derive(Default, Debug)]
struct Latest {
    speed: Option<(f64, u64)>,
    eta: Option<(f64, u64)>,
    received: u64,
}

impl Latest {
    /// Accept only finite, non-negative `value` fields of the two configured topics.
    fn update(&mut self, data: &DdsData, now_ms: u64) -> bool {
        let Some(value) = data.fields.get("value").and_then(|v| v.parse::<f64>().ok()) else {
            return false;
        };
        if !value.is_finite() || value < 0.0 {
            return false;
        }
        match data.name.as_str() {
            SPEED => self.speed = Some((value, now_ms)),
            ETA => self.eta = Some((value, now_ms)),
            _ => return false,
        }
        self.received += 1;
        true
    }

    fn state(&self, run_id: &str, domain_id: i32, now_ms: u64) -> Value {
        json!({"run_id": run_id, "owner": "qos-vehicle-bridge", "source": "filtergateway-vehicle-manager",
            "transport": "rtps-udp", "domainId": domain_id,
            "ready": self.speed.is_some() && self.eta.is_some(),
            "speedKmh": self.speed.map(|s| s.0), "speedRxUnixMs": self.speed.map(|s| s.1),
            "etaSeconds": self.eta.map(|e| e.0), "etaRxUnixMs": self.eta.map(|e| e.1),
            "received": self.received, "updated_unix_ms": now_ms, "error": null})
    }
}

fn unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn write_json(path: &Path, value: &Value) -> std::io::Result<()> {
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&temporary, value.to_string())?;
    std::fs::rename(temporary, path)
}

async fn run(args: &Args) -> Result<(), String> {
    if !args.seconds.is_finite() || args.seconds <= 0.0 {
        return Err("Seconds must be positive".into());
    }
    let (tx, mut rx) = mpsc::channel::<DdsData>(32);
    let mut vehicle = VehicleManager::new(tx);
    // settings.yaml is parsed as JSON by DdsManager; set the domain explicitly.
    vehicle.set_domain_id(args.domain_id);
    for topic in [SPEED, ETA] {
        if !vehicle.list_available_types().iter().any(|t| t == topic) {
            return Err(format!("{topic} IDL is not registered in FilterGateway"));
        }
        // The existing listener uses the topic name as the DDS type name.
        vehicle.subscribe_topic(topic.into(), topic.into()).await.map_err(|e| e.to_string())?;
    }
    let ack = PathBuf::from(format!("{}.vehicle-receiver.ack", args.pause_file.display()));
    let started = tokio::time::Instant::now();
    let mut latest = Latest::default();
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    write_json(&args.counter_file, &latest.state(&args.run_id, args.domain_id, unix_ms())).map_err(|e| e.to_string())?;
    while started.elapsed().as_secs_f64() < args.seconds {
        tokio::select! {
            data = rx.recv() => {
                let data = data.ok_or("DDS channel closed")?;
                if latest.update(&data, unix_ms()) {
                    write_json(&args.counter_file, &latest.state(&args.run_id, args.domain_id, unix_ms())).map_err(|e| e.to_string())?;
                }
            }
            _ = tick.tick() => {
                // Pause acknowledgement only; reception continues so ETA stays fresh while paused.
                if args.pause_file.exists() { std::fs::write(&ack, b"").map_err(|e| e.to_string())?; }
                else { let _ = std::fs::remove_file(&ack); }
            }
        }
    }
    let _ = std::fs::remove_file(&ack);
    Ok(())
}

#[tokio::main]
async fn main() {
    // Initialize the Pullpiri logger used by the reused DDS code.
    let _ = common::logd::logger::init_async_logger("qos-vehicle-bridge").await;
    let args = Args::parse();
    if let Err(error) = run(&args).await {
        let _ = write_json(&args.counter_file, &json!({"run_id": args.run_id, "error": error, "updated_unix_ms": unix_ms()}));
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn sample(name: &str, value: &str) -> DdsData {
        DdsData { name: name.into(), value: format!("{{\"value\":{value}}}"),
            fields: HashMap::from([("value".to_string(), value.to_string())]) }
    }

    #[test]
    fn records_latest_speed_and_eta_with_receive_time() {
        let mut latest = Latest::default();
        assert!(latest.update(&sample(SPEED, "120.0"), 10));
        assert!(!latest.state("r", 100, 10)["ready"].as_bool().unwrap());
        assert!(latest.update(&sample(ETA, "300.5"), 20));
        let state = latest.state("r", 100, 30);
        assert_eq!(state["ready"], true);
        assert_eq!(state["speedKmh"], 120.0);
        assert_eq!(state["etaSeconds"], 300.5);
        assert_eq!(state["etaRxUnixMs"], 20);
    }

    #[test]
    fn ignores_unknown_topics_and_invalid_values() {
        let mut latest = Latest::default();
        assert!(!latest.update(&sample("Other", "1"), 1));
        assert!(!latest.update(&sample(ETA, "-1"), 1));
        assert!(!latest.update(&sample(ETA, "NaN"), 1));
        assert!(!latest.update(&DdsData { name: ETA.into(), value: "{}".into(), fields: HashMap::new() }, 1));
        assert_eq!(latest.received, 0);
    }

    #[test]
    fn vehicle_idl_types_are_generated_by_filtergateway() {
        let (tx, _rx) = mpsc::channel(1);
        let types = VehicleManager::new(tx).list_available_types();
        assert!(types.contains(&SPEED.to_string()) && types.contains(&ETA.to_string()));
    }
}