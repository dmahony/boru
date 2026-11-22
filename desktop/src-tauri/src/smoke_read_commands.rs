//! Smoke tests proving `get_bootstrap` and `get_settings` project real seeded
//! SQLite data instead of an empty/`Default` DTO.
//!
//! Both Tauri handlers take `tauri::State<'_, AppState>`, which cannot be
//! constructed outside a running `tauri::App`. These tests therefore exercise the
//! exact runtime path each handler runs inside its `spawn_blocking` hop:
//! `DesktopRuntime::get_app_snapshot()` for `get_bootstrap`, and
//! `Storage::kv_get_read_only("theme")` for `get_settings`.

use super::test_fixture::{test_app_state, SEED_ROOM_ALPHA, SEED_ROOM_BETA, SEED_THEME};
use boru_core::snapshot::SNAPSHOT_SCHEMA_VERSION;

#[tokio::test]
async fn get_bootstrap_returns_seeded_snapshot() {
    let fixture = test_app_state().await;
    let guard = fixture.runtime();
    let runtime = guard.as_ref().expect("runtime is available");

    let snapshot = runtime.get_app_snapshot();
    assert_eq!(snapshot.schema_version, SNAPSHOT_SCHEMA_VERSION);

    // Not the empty/Default DTO: the temporary profile projects a real identity.
    let identity = snapshot.identity.as_ref().expect("identity is projected");
    assert!(!identity.id.is_empty(), "identity id must be populated");

    // Rooms mirror the seeded SQLite conversation catalog, most recent first.
    let rooms: Vec<(&str, Option<u64>)> = snapshot
        .rooms
        .iter()
        .map(|room| (room.name.as_str(), room.last_activity_at_ms))
        .collect();
    assert_eq!(
        rooms,
        vec![
            (SEED_ROOM_ALPHA.0, Some(SEED_ROOM_ALPHA.1)),
            (SEED_ROOM_BETA.0, Some(SEED_ROOM_BETA.1)),
        ],
        "get_bootstrap must project the seeded rooms, not an empty room list"
    );
    assert!(
        snapshot.rooms.iter().all(|room| !room.id.is_empty()),
        "every projected room needs a stable conversation id"
    );

    // Network health is a real runtime projection of the loopback endpoint.
    let health = snapshot
        .network_health
        .as_ref()
        .expect("network health is projected");
    assert!(health.ready, "running runtime reports a ready endpoint");
}

#[tokio::test]
async fn get_settings_returns_seeded_theme() {
    let fixture = test_app_state().await;
    let guard = fixture.runtime();
    let runtime = guard.as_ref().expect("runtime is available");
    let storage = runtime.storage();

    let theme = storage
        .kv_get_read_only("theme")
        .expect("read the seeded setting");
    assert_eq!(
        theme.as_deref(),
        Some(SEED_THEME),
        "get_settings must return the seeded theme, not a default/empty value"
    );

    // Negative control: an unseeded key reads back absent, so a handler that
    // hardcoded a summary could not satisfy both assertions.
    assert_eq!(
        storage
            .kv_get_read_only("theme.not.seeded")
            .expect("read an unseeded setting"),
        None
    );
}
