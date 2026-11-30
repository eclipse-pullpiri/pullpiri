/*
* SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
* SPDX-License-Identifier: Apache-2.0
*/
//! Record actual call boundaries without delaying execution for visualization.
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
static SEQUENCE: AtomicU64 = AtomicU64::new(0); // Use distinct event and call identifiers across threads.
static CALL_SEQUENCE: AtomicU64 = AtomicU64::new(0);
static INSTANCE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

// Record a terminal event even when a call returns early with an error.
pub struct Call {
    from: &'static str,
    to: &'static str,
    operation: &'static str,
    correlation: String,
    start: Instant,
    success: bool,
}
impl Call {
    // Use process-scoped identifiers to distinguish previous runs.
    pub fn new(from: &'static str, to: &'static str, operation: &'static str) -> Self {
        let instance = INSTANCE.get_or_init(|| format!("native-{}-{}", std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()));
        let call = Self { from, to, operation, correlation:format!("{instance}-op-{}", CALL_SEQUENCE.fetch_add(1,Ordering::Relaxed)+1), start:Instant::now(), success:false };
        call.emit("request");
        call
    }
    // Record success only after explicit caller confirmation.
    pub fn success(&mut self) { self.success=true; }
    // Emit structured boundary logs with original timestamps and durations.
    fn emit(&self, phase: &str) {
        let instance=INSTANCE.get().unwrap();
        let sequence=SEQUENCE.fetch_add(1,Ordering::Relaxed)+1;
        let returning=phase!="request";
        println!("PULLPIRI_NATIVE_EVENT {}",serde_json::json!({
            "type":"pullpiri.native.event","schema_version":1,"producer":"native",
            "event_id":format!("{instance}:{sequence}"),"process_instance_id":instance,
            "correlation_id":self.correlation,"sequence":sequence,
            "timestamp_unix_ms":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64,
            "monotonic_ms":self.start.elapsed().as_millis() as u64,
            "from":if returning {self.to}else{self.from},"to":if returning {self.from}else{self.to},
            "operation":self.operation,"phase":phase,
            "event":if phase=="request" {"CallStarted"}else if phase=="return" {"CallSucceeded"}else{"CallFailed"},
            "level":if phase=="request" {"INFO"}else if phase=="return" {"OK"}else{"ERROR"},
            "duration_ms":if returning {Some(self.start.elapsed().as_secs_f64()*1000.0)}else{None},
            "payload":{}
        }));
    }
}
// Treat calls leaving scope without explicit success as failures.
impl Drop for Call {
    fn drop(&mut self) {self.emit(if self.success {"return"}else{"error"});}
}
