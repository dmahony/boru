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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[tokio::test]
    async fn opt_in_aggregation_preserves_sync_and_async_results_without_payloads() {
        let _guard = ENV_LOCK.lock().unwrap();
        let original = std::env::var_os("BORU_TAURI_IPC_METRICS");
        unsafe { std::env::remove_var("BORU_TAURI_IPC_METRICS"); }
        assert!(!enabled());
        let disabled = measure("test.disabled.unique", 91, || "private-disabled-secret");
        assert_eq!(disabled, "private-disabled-secret");
        assert!(!snapshot().contains_key("test.disabled.unique"));

        unsafe { std::env::set_var("BORU_TAURI_IPC_METRICS", "1"); }
        let payload = "user-data-secret-that-must-not-be-retained";
        let sync: Result<&str, &'static str> = measure("test.sync.unique", payload.len(), || Ok(payload));
        assert_eq!(sync, Ok(payload));
        let failure: Result<(), &'static str> = measure("test.error.unique", 17, || Err("original-error"));
        assert_eq!(failure, Err("original-error"));
        let asynchronous: Result<&str, &'static str> = measure_async(
            "test.async.unique", 23, async { Ok(payload) },
        ).await;
        assert_eq!(asynchronous, Ok(payload));
        let async_error: Result<(), &'static str> = measure_async(
            "test.async-error.unique", 29, async { Err("async-original-error") },
        ).await;
        assert_eq!(async_error, Err("async-original-error"));

        let snapshot = snapshot();
        for name in ["test.sync.unique", "test.error.unique", "test.async.unique", "test.async-error.unique"] {
            let aggregate = snapshot.get(name).expect("aggregate recorded");
            assert_eq!(aggregate.count, 1);
            assert!(aggregate.elapsed_ns > 0);
        }
        assert_eq!(snapshot["test.sync.unique"].payload_bytes, payload.len() as u64);
        assert_eq!(snapshot["test.error.unique"].payload_bytes, 17);
        assert_eq!(snapshot["test.async.unique"].payload_bytes, 23);
        let serialized = format!("{snapshot:?}");
        assert!(!serialized.contains(payload));
        assert!(!serialized.contains("original-error"));
        assert!(!serialized.contains("user-data"));

        match original {
            Some(value) => unsafe { std::env::set_var("BORU_TAURI_IPC_METRICS", value); },
            None => unsafe { std::env::remove_var("BORU_TAURI_IPC_METRICS"); },
        }
    }
}
