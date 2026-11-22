//! Default-call equality for `list_conversations`.
//!
//! The command takes no arguments (`State<AppState>` only) and must return the
//! rows that actually live in this run's SQLite profile. These tests seed known
//! identifying values — including the harness's unique per-run sentinel room —
//! and compare **full row fields**, so an implementation that returns an empty
//! vec, a length-only DTO, or hardcoded/static data cannot pass.

use super::test_fixture::{SEED_ROOM_ALPHA, SEED_ROOM_BETA};
use super::test_harness::Harness;
use boru_core::snapshot::RoomSnapshot;

fn assert_room(row: &RoomSnapshot, seed: u8, name: &str, last_activity_at_ms: u64) {
    assert_eq!(
        row,
        &RoomSnapshot {
            id: boru_core::proto::TopicId::from_bytes([seed; 32]).to_string(),
            name: name.to_owned(),
            topic: None,
            participant_count: None,
            last_activity_at_ms: Some(last_activity_at_ms),
        },
        "full room snapshot for {name}"
    );
}

/// Several rows: the default call must equal the complete seeded set, in
/// `last_seen_at_unix_ms` DESC order (the reverse of fixture insertion order),
/// with the per-run sentinel row present exactly once.
#[tokio::test]
async fn default_list_conversations_equals_the_complete_seeded_room_list() {
    let harness = Harness::new().await;
    let rooms = harness.conversations().await;

    assert_eq!(rooms.len(), 3, "expected exactly the seeded rows");
    assert_room(
        &rooms[0],
        0xC3,
        &harness.sentinel.room_name,
        harness.sentinel.room_last_seen_ms,
    );
    assert_room(&rooms[1], 0xA1, SEED_ROOM_ALPHA.0, SEED_ROOM_ALPHA.1);
    assert_room(&rooms[2], 0xB2, SEED_ROOM_BETA.0, SEED_ROOM_BETA.1);

    // Activity ordering is strictly descending, i.e. not insertion order.
    let activity: Vec<Option<u64>> = rooms.iter().map(|room| room.last_activity_at_ms).collect();
    assert_eq!(
        activity,
        vec![
            Some(harness.sentinel.room_last_seen_ms),
            Some(SEED_ROOM_ALPHA.1),
            Some(SEED_ROOM_BETA.1),
        ]
    );

    // The sentinel row can only come from this harness instance's own write.
    let sentinel_rows: Vec<&RoomSnapshot> = rooms
        .iter()
        .filter(|room| room.name == harness.sentinel.room_name)
        .collect();
    assert_eq!(sentinel_rows.len(), 1, "sentinel room appears exactly once");
    assert_eq!(
        sentinel_rows[0].last_activity_at_ms,
        Some(harness.sentinel.room_last_seen_ms)
    );

    // No duplicate identifiers across the returned set.
    let ids: std::collections::HashSet<&str> = rooms.iter().map(|room| room.id.as_str()).collect();
    assert_eq!(ids.len(), rooms.len(), "duplicate conversation ids");
}

/// Single row: with only the sentinel room left in the profile, a constant or
/// fixture-shaped result (three rows / the two deterministic rooms) fails.
#[tokio::test]
async fn default_list_conversations_returns_only_the_single_remaining_room() {
    let harness = Harness::new().await;

    let remaining = harness.keep_only_sentinel_room().await;
    assert_eq!(remaining, 1, "only the sentinel room must remain");

    let rooms = harness.conversations().await;
    assert_eq!(rooms.len(), 1, "default call returns only the seeded row");
    assert_room(
        &rooms[0],
        0xC3,
        &harness.sentinel.room_name,
        harness.sentinel.room_last_seen_ms,
    );
    assert_eq!(rooms[0].topic, None);
}
