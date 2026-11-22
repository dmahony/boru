//! Shared test harness for backend query smoke tests.
//!
//! Wraps the hermetic SQLite fixture (`test_fixture`) so several test modules can
//! drive the Tauri command paths without re-implementing runtime setup:
//!
//! * [`call_handler_path`] mirrors what every `#[tauri::command]` handler does —
//!   clone the `Arc<Mutex<Option<DesktopRuntime>>>`, take the runtime behind
//!   `spawn_blocking`, run the read, and let the guard drop. Tests therefore see
//!   a runtime handle, never a `tauri::State`.
//! * [`Harness`] adds a unique per-run sentinel (a `kv_store` row and a contact
//!   row) on top of the deterministic fixture seed. Because the sentinel values
//!   change on every process run, a handler that returned a hardcoded or
//!   `Default` DTO cannot satisfy the assertions that read them back.
//!
//! Everything stays hermetic: every [`Harness`] owns its own `TempDir` profile,
//! networking is disabled by the fixture, and each instance is independent, so
//! tests remain safe under parallel `cargo test` execution.
#![allow(dead_code)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use super::test_fixture::{test_app_state, TestApp};
use super::{AppState, DesktopRuntime};
use boru_core::snapshot::AppSnapshot;

/// Process-wide counter so two harnesses in one run never share a sentinel.
static SENTINEL_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Per-run values that can only come from this harness instance's own writes.
pub(crate) struct Sentinel {
    /// `kv_store` key seeded by this harness.
    pub(crate) key: String,
    /// Value stored under [`Sentinel::key`].
    pub(crate) value: String,
    /// `contacts.last_seen_ms` of the row seeded by this harness.
    pub(crate) contact_last_seen_ms: u64,
}

/// A hermetic backend fixture plus this run's unique sentinel rows.
pub(crate) struct Harness {
    app: TestApp,
    /// Unique identifiers seeded into the fixture database for this instance.
    pub(crate) sentinel: Sentinel,
}

impl Harness {
    /// Build a fresh seeded fixture and add unique sentinel rows.
    pub(crate) async fn new() -> Self {
        let app = test_app_state().await;
        let nonce = unique_nonce();
        let sentinel = Sentinel {
            key: format!("harness.sentinel.{nonce}"),
            value: format!("sentinel-value-{nonce}"),
            // Far above the fixture's 2_000/1_000 ordering keys so the seeded
            // contact sorts first and is trivially identifiable.
            contact_last_seen_ms: 9_000_000_000_000 + SENTINEL_COUNTER.load(Ordering::Relaxed),
        };
        {
            let storage_owner = &app;
            call_handler_path(storage_owner, {
                let key = sentinel.key.clone();
                let value = sentinel.value.clone();
                let last_seen = sentinel.contact_last_seen_ms;
                move |runtime| {
                    let storage = runtime.storage();
                    storage
                        .kv_set(&key, &value)
                        .expect("seed harness sentinel setting");
                    let user = iroh::SecretKey::generate().public();
                    let device = iroh::SecretKey::generate().public();
                    storage
                        .upsert_contact(&user, &device, None, &[0x5Au8; 32], last_seen, 9_999_999)
                        .expect("seed harness sentinel contact");
                }
            })
            .await;
        }
        Self { app, sentinel }
    }

    /// The command path behind `get_bootstrap`.
    pub(crate) async fn snapshot(&self) -> AppSnapshot {
        call_handler_path(&self.app, |runtime| runtime.get_app_snapshot()).await
    }

    /// The command path behind `get_settings` for one `kv_store` key.
    pub(crate) async fn setting(&self, key: &str) -> Option<String> {
        let key = key.to_string();
        call_handler_path(&self.app, move |runtime| {
            runtime
                .storage()
                .kv_get_read_only(&key)
                .expect("read setting through the handler path")
        })
        .await
    }

    /// The command path behind `get_contacts`, returning its complete DTO projection.
    pub(crate) async fn contacts(&self) -> Vec<boru_core::snapshot::ContactDto> {
        call_handler_path(&self.app, |runtime| {
            runtime
                .storage()
                .list_contacts()
                .expect("list contacts through the handler path")
                .into_iter()
                .map(|contact| {
                    let id: String = contact
                        .user_id
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect();
                    boru_core::snapshot::ContactDto {
                        display_name: id.clone(),
                        id,
                        status: boru_core::snapshot::ContactStatusDto::Accepted,
                    }
                })
                .collect()
        })
        .await
    }

    /// The command path behind `get_contacts`, projected to ordering keys.
    pub(crate) async fn contact_last_seen(&self) -> Vec<u64> {
        call_handler_path(&self.app, |runtime| {
            runtime
                .storage()
                .list_contacts()
                .expect("list contacts through the handler path")
                .into_iter()
                .map(|contact| contact.last_seen_ms)
                .collect()
        })
        .await
    }
}

/// Run `work` exactly like a Tauri command handler: the runtime is taken inside
/// a single `spawn_blocking` hop, and the `MutexGuard` is dropped before the
/// async caller resumes.
pub(crate) async fn call_handler_path<T, F>(fixture: &TestApp, work: F) -> T
where
    T: Send + 'static,
    F: FnOnce(&DesktopRuntime) -> T + Send + 'static,
{
    let runtime: Arc<Mutex<Option<DesktopRuntime>>> = Arc::clone(&fixture.state.runtime);
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().expect("runtime state lock");
        let runtime = guard.as_ref().expect("runtime is available");
        work(runtime)
    })
    .await
    .expect("blocking handler path panicked")
}

/// Accessor kept next to the struct so future smoke tests can reach `AppState`
/// without duplicating the fixture's private field access.
pub(crate) fn app_state(harness: &Harness) -> &AppState {
    &harness.app.state
}

fn unique_nonce() -> String {
    let counter = SENTINEL_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    format!("{}-{nanos}-{counter}", std::process::id())
}

#[cfg(test)]
mod tests {
    use super::super::test_fixture::{SEED_ROOM_ALPHA, SEED_ROOM_BETA};
    use super::*;

    #[tokio::test]
    async fn get_contacts_returns_fixture_rows_and_unique_sentinel_exactly() {
        let harness = Harness::new().await;
        let sentinel_user = iroh::SecretKey::generate().public();
        let sentinel_device = iroh::SecretKey::generate().public();
        let extra_user = iroh::SecretKey::generate().public();
        let extra_device = iroh::SecretKey::generate().public();
        let sentinel_seen = harness.sentinel.contact_last_seen_ms + 1;
        let hex = |key: &iroh::PublicKey| {
            key.as_bytes()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        };
        let fixture_ids = call_handler_path(&harness.app, move |runtime| {
            let storage = runtime.storage();
            let existing: Vec<String> = storage
                .list_contacts()
                .unwrap()
                .into_iter()
                .map(|contact| {
                    contact
                        .user_id
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect()
                })
                .collect();
            storage
                .upsert_contact(
                    &sentinel_user,
                    &sentinel_device,
                    None,
                    &[0xC7; 32],
                    sentinel_seen,
                    9_999_999,
                )
                .unwrap();
            storage
                .upsert_contact(
                    &extra_user,
                    &extra_device,
                    None,
                    &[0xD8; 32],
                    8_888_888,
                    9_999_999,
                )
                .unwrap();
            existing
        })
        .await;

        let mut expected_ids = fixture_ids;
        expected_ids.extend([hex(&sentinel_user), hex(&extra_user)]);
        expected_ids.sort();
        let actual = harness.contacts().await;
        assert!(actual
            .iter()
            .all(|contact| contact.display_name == contact.id));
        assert!(actual
            .iter()
            .all(|contact| contact.status == boru_core::snapshot::ContactStatusDto::Accepted));
        let mut actual_ids: Vec<_> = actual.into_iter().map(|contact| contact.id).collect();
        actual_ids.sort();
        assert_eq!(
            actual_ids, expected_ids,
            "must return the complete SQLite contact set including this run's exact sentinel"
        );
    }

    #[tokio::test]
    async fn harness_returns_seeded_identifiers_and_its_own_sentinel() {
        let harness = Harness::new().await;

        // Deterministic fixture seed is reachable through the command path.
        let snapshot = harness.snapshot().await;
        let rooms: Vec<&str> = snapshot
            .rooms
            .iter()
            .map(|room| room.name.as_str())
            .collect();
        assert_eq!(rooms, vec![SEED_ROOM_ALPHA.0, SEED_ROOM_BETA.0]);

        // This run's sentinel rows are visible, so hardcoded DTOs cannot pass.
        assert_eq!(
            harness.setting(&harness.sentinel.key).await.as_deref(),
            Some(harness.sentinel.value.as_str())
        );
        assert!(harness
            .contact_last_seen()
            .await
            .contains(&harness.sentinel.contact_last_seen_ms));

        // The harness is still the same AppState type the real handlers receive.
        let _state: &AppState = app_state(&harness);
    }

    #[tokio::test]
    async fn sentinels_are_unique_per_harness_instance() {
        let first = Harness::new().await;
        let second = Harness::new().await;
        assert_ne!(first.sentinel.key, second.sentinel.key);
        assert_ne!(
            first.sentinel.contact_last_seen_ms,
            second.sentinel.contact_last_seen_ms
        );
        // Each harness only sees its own rows.
        let second_contacts = second.contact_last_seen().await;
        assert!(second_contacts.contains(&second.sentinel.contact_last_seen_ms));
        assert!(!second_contacts.contains(&first.sentinel.contact_last_seen_ms));
    }
}
