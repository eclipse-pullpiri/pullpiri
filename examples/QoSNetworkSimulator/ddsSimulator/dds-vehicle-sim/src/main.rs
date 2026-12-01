/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Virtual vehicle publisher. Topic, type and field names match the Pullpiri IDL files
//! `VehicleSpeed.idl` and `DestinationEta.idl` so the existing FilterGateway listener receives them.
use clap::Parser;
use dust_dds::domain::domain_participant_factory::DomainParticipantFactory;
use dust_dds::infrastructure::{qos::QosKind, status::NO_STATUS};
use dust_dds::topic_definition::type_support::DdsType;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(DdsType, Debug, Clone)]
struct VehicleSpeed {
    value: f64,
}

#[derive(DdsType, Debug, Clone)]
struct DestinationEta {
    value: f64,
}

#[derive(Parser, Debug)]
#[command(about = "Publish virtual vehicle speed (km/h) and destination ETA (s) over DDS")]
struct Args {
    #[arg(long)]
    run_id: String,
    /// Lowest speed of the 1-second speed profile.
    #[arg(long)]
    min_speed_kmh: f64,
    /// Highest speed of the 1-second speed profile.
    #[arg(long)]
    max_speed_kmh: f64,
    /// Largest change from the previous second's speed.
    #[arg(long, default_value_t = 3.0)]
    speed_step_kmh: f64,
    #[arg(long)]
    border_km: f64,
    #[arg(long, default_value_t = 1)]
    playback_rate: u32,
    #[arg(long, default_value_t = 1000)]
    period_ms: u64,
    #[arg(long, default_value_t = 100)]
    domain_id: i32,
    /// Active (unpaused, released) seconds before the publisher exits.
    #[arg(long)]
    seconds: f64,
    #[arg(long)]
    pause_file: PathBuf,
    #[arg(long)]
    start_gate: Option<PathBuf>,
    #[arg(long)]
    counter_file: PathBuf,
}

impl Args {
    fn validate(&self) -> Result<(), String> {
        let speed = |v: f64| v.is_finite() && (10.0..=150.0).contains(&v);
        if !speed(self.min_speed_kmh) || !speed(self.max_speed_kmh) || self.min_speed_kmh > self.max_speed_kmh {
            return Err("Speed must be 10..150 km/h with Min <= Max".into());
        }
        if !self.speed_step_kmh.is_finite() || !(0.1..=30.0).contains(&self.speed_step_kmh) {
            return Err("Speed step must be 0.1..30 km/h".into());
        }
        if !self.border_km.is_finite() || !(0.01..=1000.0).contains(&self.border_km) {
            return Err("Border distance must be 0.01..1000 km".into());
        }
        if ![1, 5, 10].contains(&self.playback_rate) {
            return Err("Playback rate must be 1, 5 or 10".into());
        }
        if !(100..=5000).contains(&self.period_ms) {
            return Err("Publish period must be 100..5000 ms".into());
        }
        if !self.seconds.is_finite() || self.seconds <= 0.0 {
            return Err("Seconds must be positive".into());
        }
        Ok(())
    }
}

/// Speed changes once per active second inside [min, max], never more than `step` from the
/// previous value, and is steered so the running average stays close to (min + max) / 2.
struct SpeedProfile {
    min: f64,
    max: f64,
    step: f64,
    current: f64,
    sum: f64,
    count: u64,
    rng: u64,
}

impl SpeedProfile {
    fn new(min: f64, max: f64, step: f64, seed: u64) -> Self {
        let mean = (min + max) / 2.0;
        Self { min, max, step, current: mean, sum: 0.0, count: 0, rng: seed | 1 }
    }

    fn mean(&self) -> f64 {
        (self.min + self.max) / 2.0
    }

    /// Deterministic xorshift64 in [0, 1); the run id seeds it for reproducible runs.
    fn random(&mut self) -> f64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 11) as f64 / (1u64 << 53) as f64
    }

    fn next(&mut self) -> f64 {
        let mean = self.mean();
        let average = if self.count == 0 { mean } else { self.sum / self.count as f64 };
        // Aim above the mean when the running average is low (and vice versa).
        let target = (2.0 * mean - average).clamp(self.min, self.max);
        let noise = (self.random() * 2.0 - 1.0) * self.step;
        let delta = (noise + 0.3 * (target - self.current)).clamp(-self.step, self.step);
        self.current = (self.current + delta).clamp(self.min, self.max);
        self.sum += self.current;
        self.count += 1;
        self.current
    }
}

/// Navigation-style ETA in real driving seconds: remaining distance at the planned mean speed.
/// Using the mean (not the instantaneous speed) keeps ETA stable while speed fluctuates.
fn eta_seconds(remaining_km: f64, mean_kmh: f64) -> f64 {
    remaining_km.max(0.0) / mean_kmh * 3600.0
}

fn seed(run_id: &str) -> u64 {
    run_id.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x1000_0000_01b3))
}

fn unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn write_json(path: &Path, value: &serde_json::Value) -> std::io::Result<()> {
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&temporary, value.to_string())?;
    std::fs::rename(temporary, path)
}

fn run(args: &Args) -> Result<(), String> {
    let participant = DomainParticipantFactory::get_instance()
        .create_participant(args.domain_id, QosKind::Default, None, NO_STATUS)
        .map_err(|e| format!("Failed to create participant: {e:?}"))?;
    let publisher = participant
        .create_publisher(QosKind::Default, None, NO_STATUS)
        .map_err(|e| format!("Failed to create publisher: {e:?}"))?;
    // The Pullpiri listener uses the topic name as the type name.
    let speed_topic = participant
        .create_topic::<VehicleSpeed>("VehicleSpeed", "VehicleSpeed", QosKind::Default, None, NO_STATUS)
        .map_err(|e| format!("Failed to create VehicleSpeed topic: {e:?}"))?;
    let eta_topic = participant
        .create_topic::<DestinationEta>("DestinationEta", "DestinationEta", QosKind::Default, None, NO_STATUS)
        .map_err(|e| format!("Failed to create DestinationEta topic: {e:?}"))?;
    let speed_writer = publisher
        .create_datawriter::<VehicleSpeed>(&speed_topic, QosKind::Default, None, NO_STATUS)
        .map_err(|e| format!("Failed to create VehicleSpeed writer: {e:?}"))?;
    let eta_writer = publisher
        .create_datawriter::<DestinationEta>(&eta_topic, QosKind::Default, None, NO_STATUS)
        .map_err(|e| format!("Failed to create DestinationEta writer: {e:?}"))?;

    let ack = PathBuf::from(format!("{}.vehicle-publisher.ack", args.pause_file.display()));
    let period = Duration::from_millis(args.period_ms);
    let mut profile = SpeedProfile::new(args.min_speed_kmh, args.max_speed_kmh, args.speed_step_kmh, seed(&args.run_id));
    let mean = profile.mean();
    let mut speed = profile.current;
    let mut elapsed = 0.0;
    let mut next_change = 1.0;
    let mut driven_km = 0.0;
    let mut last = Instant::now();
    let mut next_publish = Instant::now();
    let mut published: u64 = 0;
    while elapsed < args.seconds {
        let now = Instant::now();
        let paused = args.pause_file.exists();
        let gated = args.start_gate.as_ref().is_some_and(|g| g.exists());
        if paused {
            std::fs::write(&ack, b"").map_err(|e| e.to_string())?;
        } else {
            let _ = std::fs::remove_file(&ack);
            if !gated {
                let dt = now.duration_since(last).as_secs_f64();
                // Playback scales driving time, so distance advances `rate` real seconds per second.
                driven_km += speed * dt * f64::from(args.playback_rate) / 3600.0;
                elapsed += dt;
                while elapsed >= next_change {
                    speed = profile.next();
                    next_change += 1.0;
                }
            }
        }
        last = now;
        let remaining_km = (args.border_km - driven_km).max(0.0);
        let eta = eta_seconds(remaining_km, mean);
        // A paused, gated or arrived vehicle reports 0 km/h; ETA keeps its last value.
        let reported_speed = if !paused && !gated && remaining_km > 0.0 { speed } else { 0.0 };
        if now >= next_publish {
            // Samples written before the reader is discovered are not delivered by dust_dds; publish only after matching.
            let matched = |count: dust_dds::infrastructure::error::DdsResult<i32>| count.unwrap_or(0) > 0;
            let speed_matched = matched(speed_writer.get_publication_matched_status().map(|s| s.current_count));
            let eta_matched = matched(eta_writer.get_publication_matched_status().map(|s| s.current_count));
            if speed_matched && eta_matched {
                speed_writer
                    .write(&VehicleSpeed { value: reported_speed }, None)
                    .map_err(|e| format!("VehicleSpeed write failed: {e:?}"))?;
                eta_writer
                    .write(&DestinationEta { value: eta }, None)
                    .map_err(|e| format!("DestinationEta write failed: {e:?}"))?;
                published += 1;
            }
            next_publish = now + period;
            write_json(&args.counter_file, &json!({"run_id": args.run_id, "owner": "dds-vehicle-publisher",
                "ready": speed_matched && eta_matched, "matched": speed_matched && eta_matched,
                "transport": "rtps-udp", "domainId": args.domain_id,
                "speedKmh": reported_speed, "meanSpeedKmh": mean, "etaSeconds": eta, "remainingKm": remaining_km,
                "published": published, "elapsed_seconds": elapsed, "paused": paused, "startup_blocked": gated,
                "updated_unix_ms": unix_ms(), "error": null}))
            .map_err(|e| e.to_string())?;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = std::fs::remove_file(&ack);
    Ok(())
}

fn main() {
    let args = Args::parse();
    let result = args.validate().and_then(|_| run(&args));
    if let Err(error) = result {
        let _ = write_json(&args.counter_file, &json!({"run_id": args.run_id, "error": error,
            "updated_unix_ms": unix_ms()}));
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eta_uses_remaining_distance_and_mean_speed() {
        assert!((eta_seconds(10.0, 120.0) - 300.0).abs() < 1e-9);
        assert!((eta_seconds(5.0, 120.0) - 150.0).abs() < 1e-9);
        assert_eq!(eta_seconds(-1.0, 120.0), 0.0);
    }

    #[test]
    fn speed_profile_respects_bounds_step_and_mean() {
        for (min, max, step, run) in [(100.0, 140.0, 3.0, "a"), (60.0, 150.0, 3.0, "b"), (10.0, 30.0, 1.0, "c"), (90.0, 150.0, 5.0, "d")] {
            let mut profile = SpeedProfile::new(min, max, step, seed(run));
            let mut previous = profile.current;
            let mut sum = 0.0;
            for _ in 0..600 {
                let speed = profile.next();
                assert!((min..=max).contains(&speed), "{speed} outside {min}..{max}");
                assert!((speed - previous).abs() <= step + 1e-9, "step {} > {step}", (speed - previous).abs());
                sum += speed;
                previous = speed;
            }
            let mean = (min + max) / 2.0;
            assert!((sum / 600.0 - mean).abs() <= mean * 0.02, "average {} far from {mean}", sum / 600.0);
        }
    }

    #[test]
    fn fixed_speed_profile_stays_constant() {
        let mut profile = SpeedProfile::new(120.0, 120.0, 3.0, seed("fixed"));
        assert!((0..100).all(|_| profile.next() == 120.0));
    }

    #[test]
    fn rejects_out_of_range_configuration() {
        let mut args = Args::parse_from(["x", "--run-id", "r", "--min-speed-kmh", "100", "--max-speed-kmh", "140",
            "--border-km", "10", "--seconds", "330", "--pause-file", "/tmp/p", "--counter-file", "/tmp/c"]);
        assert!(args.validate().is_ok());
        args.min_speed_kmh = 150.0;
        assert!(args.validate().is_err());
        args.min_speed_kmh = 100.0;
        args.speed_step_kmh = 0.0;
        assert!(args.validate().is_err());
        args.speed_step_kmh = 3.0;
        args.playback_rate = 3;
        assert!(args.validate().is_err());
        args.playback_rate = 1;
        args.period_ms = 50;
        assert!(args.validate().is_err());
    }
}