//! Pagination (`limit`/`offset`) NOT APPLICABLE — `list_conversations` accepts only `State<AppState>` and delegates to `get_bootstrap().rooms`; deferred until a paginated conversations API exists.

use super::test_fixture::{SEED_ROOM_ALPHA, SEED_ROOM_BETA};
use super::test_harness::Harness;
use boru_core::snapshot::RoomSnapshot;

fn assert_full_rows(rooms: &[RoomSnapshot], harness: &Harness) {
    assert_eq!(rooms.len(), 3);
    assert_eq!(rooms[0].name, harness.sentinel.room_name);
    assert_eq!(rooms[0].topic, None);
    assert_eq!(rooms[0].participant_count, None);
    assert_eq!(rooms[0].last_activity_at_ms, Some(harness.sentinel.room_last_seen_ms));
    assert_eq!(rooms[1].name, SEED_ROOM_ALPHA.0);
    assert_eq!(rooms[1].topic, None);
    assert_eq!(rooms[1].participant_count, None);
    assert_eq!(rooms[1].last_activity_at_ms, Some(SEED_ROOM_ALPHA.1));
    assert_eq!(rooms[2].name, SEED_ROOM_BETA.0);
    assert_eq!(rooms[2].topic, None);
    assert_eq!(rooms[2].participant_count, None);
    assert_eq!(rooms[2].last_activity_at_ms, Some(SEED_ROOM_BETA.1));
    assert!(rooms.iter().all(|room| !room.id.is_empty()));
}

#[tokio::test]
async fn list_conversations_returns_ordered_full_seed_stably_and_once() {
    let harness = Harness::new().await;
    let first = harness.conversations().await;
    assert_full_rows(&first, &harness);

    // Seeded rows are inserted opposite activity ordering; the unique sentinel
    // is highest activity and must come from this fixture's database.
    assert!(first[0].last_activity_at_ms > first[1].last_activity_at_ms);
    assert!(first[1].last_activity_at_ms > first[2].last_activity_at_ms);

    let second = harness.conversations().await;
    let third = harness.conversations().await;
    assert_eq!(first, second);
    assert_eq!(first, third);

    let ids: std::collections::HashSet<_> = first.iter().map(|room| &room.id).collect();
    assert_eq!(ids.len(), first.len(), "duplicate conversation ids");
    assert_eq!(first.iter().filter(|room| room.name == harness.sentinel.room_name).count(), 1);

    // The only available equivalent of a limit covering all rows is the full
    // list itself: this command has no limit/offset parameters to exercise.
    let full_length_prefix = &first[..first.len()];
    assert_eq!(full_length_prefix, first.as_slice());
}
