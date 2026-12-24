//! Opt-in, in-memory aggregate Tauri IPC metrics. Enable with `BORU_TAURI_IPC_METRICS=1`.
//! Metrics contain only static operation labels, counts, elapsed nanoseconds, and byte totals.
use std::{collections::BTreeMap, sync::{Mutex, OnceLock}, time::Instant};

#[derive(Clone, Copy, Debug, Default)]
pub struct Aggregate { pub count: u64, pub elapsed_ns: u128, pub payload_bytes: u64 }
static METRICS: OnceLock<Mutex<BTreeMap<&'static str, Aggregate>>> = OnceLock::new();

pub fn enabled() -> bool { std::env::var_os("BORU_TAURI_IPC_METRICS").is_some_and(|v| v == "1") }

/// Measure a named boundary. The callback must provide only a byte count; no value is retained.
pub fn measure<T>(name: &'static str, payload_bytes: usize, operation: impl FnOnce() -> T) -> T {
    if !enabled() { return operation(); }
    let start = Instant::now();
    let value = operation();
    record(name, start.elapsed().as_nanos(), payload_bytes);
    value
}

/// Async equivalent; preserves the original output/error unchanged.
pub async fn measure_async<T>(name: &'static str, payload_bytes: usize, operation: impl std::future::Future<Output = T>) -> T {
    if !enabled() { return operation.await; }
    let start = Instant::now();
    let value = operation.await;
    record(name, start.elapsed().as_nanos(), payload_bytes);
    value
}

fn record(name: &'static str, elapsed_ns: u128, payload_bytes: usize) {
    if let Ok(mut values) = METRICS.get_or_init(Default::default).lock() {
        let entry = values.entry(name).or_default();
        entry.count += 1;
        entry.elapsed_ns += elapsed_ns;
        entry.payload_bytes += payload_bytes as u64;
    }
}

/// In-memory snapshot for tests/diagnostic follow-up. Never emits payload data.
pub fn snapshot() -> BTreeMap<&'static str, Aggregate> {
    METRICS.get_or_init(Default::default).lock().map(|values| values.clone()).unwrap_or_default()
}
