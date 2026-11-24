pub(crate) mod common;

#[tokio::test]
async fn get_bootstrap_smoke_test() {
    let harness = common::Harness::new().await;
    let response = harness.invoke("get_bootstrap", serde_json::json!({}));
    assert!(response.is_ok(), "get_bootstrap IPC response: {response:?}");
}

const ROOM_ID: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";

#[tokio::test]
async fn list_rooms_projects_seeded_snapshot_room() {
    let harness = common::Harness::new().await;
    let rooms = harness.invoke("list_rooms", serde_json::json!({})).unwrap();
    let alpha = rooms.as_array().unwrap().iter().find(|room| room["id"] == ROOM_ID).unwrap();
    assert_eq!(alpha["name"], "Fixture Alpha");
    assert_eq!(alpha["lastMessageSummary"], serde_json::Value::Null);
    assert_eq!(alpha["unreadCount"], 0);
}

#[tokio::test]
async fn open_room_returns_the_shared_first_history_page() {
    let harness = common::Harness::new().await;
    let opened = harness.invoke("open_room", serde_json::json!({"conversationId": ROOM_ID})).unwrap();
    let page = harness.invoke("get_messages_page", serde_json::json!({"conversationId": ROOM_ID, "cursor": null, "limit": 50, "requestId": "test-page"})).unwrap();
    assert_eq!(opened["room"]["name"], "Fixture Alpha");
    assert_eq!(opened["room"]["unreadCount"], 0);
    let opened_bodies: Vec<_> = opened["messages"].as_array().unwrap().iter().map(|item| &item["body"]).collect();
    let page_bodies: Vec<_> = page["items"].as_array().unwrap().iter().map(|item| &item["body"]).collect();
    assert_eq!(opened_bodies, page_bodies);
    assert_eq!(opened["messages"].as_array().unwrap().len(), 50);
    assert!(opened["nextCursor"].is_string());
}

#[tokio::test]
async fn send_message_returns_receipt_and_replay_conflicts_without_second_send() {
    let harness = common::Harness::new().await;
    let request = serde_json::json!({"args":{"request":{"idempotencyKey":"integration-send-1","conversationId":vec![0xA1;32],"text":"command path test","threadTarget":null}}});
    let first = harness.invoke("send_message", request.clone());
    assert!(first.is_ok(), "first send should succeed: {first:?}");
    let receipt = first.unwrap();
    assert!(receipt["eventId"].is_number());
    assert_eq!(receipt["messageHash"].as_str().unwrap().len(), 64);
    let second = harness.invoke("send_message", request);
    assert!(second.is_err(), "replayed idempotency key must conflict");
    let error = second.unwrap_err();
    assert!(error.to_ascii_lowercase().contains("conflict"), "unexpected error: {error}");
    assert!(!error.contains("/home/") && !error.contains("secret_key"), "error leaked local details: {error}");
}

#[tokio::test]
async fn mark_read_clears_one_remote_message_unread_count() {
    let harness = common::Harness::new().await;
    let fixture = harness.fixture();
    let runtime_guard = fixture.runtime();
    let runtime = runtime_guard.as_ref().expect("runtime is available");
    let persistence = crate::persistence::MessagePersistence::from_store(runtime.message_store());
    let room = [0xA1; 32];
    let remote_sender = [0x99; 32];
    let local_user = [0x88; 32];
    let message_hash = [0x77; 32];
    persistence
        .insert_message(crate::persistence::MessageRecord {
            hash: &message_hash,
            room: &room,
            sender: &remote_sender,
            timestamp_ms: 1_700_000_003_000,
            kind: "text",
            body: "remote unread fixture",
            signed_bytes: None,
            local_user: &local_user,
        })
        .unwrap();
    drop(runtime_guard);

    let rooms = harness.invoke("list_rooms", serde_json::json!({})).unwrap();
    let alpha = rooms.as_array().unwrap().iter().find(|room| room["id"] == ROOM_ID).unwrap();
    assert_eq!(alpha["unreadCount"], 1);

    let previous = harness.invoke("mark_read", serde_json::json!({"request":{"conversationId":room}})).unwrap();
    assert_eq!(previous, serde_json::json!(1));

    let rooms = harness.invoke("list_rooms", serde_json::json!({})).unwrap();
    let alpha = rooms.as_array().unwrap().iter().find(|room| room["id"] == ROOM_ID).unwrap();
    assert_eq!(alpha["unreadCount"], 0);
}

#[tokio::test]
async fn mark_read_returns_exact_zero_and_room_reads_remain_clear() {
    let harness = common::Harness::new().await;
    // The seeded Fixture Alpha history lives in the backfill `chat_messages`
    // table, which creates no `conversation_meta` row, so `mark_read` would
    // report `None` (JSON null) rather than a concrete count. Seed that row
    // through the production persistence adapter with a LOCAL sender: the
    // remote-sender branch is what increments unread, so this lands the room in
    // the real "row present, unread == 0" state without touching production
    // unread logic.
    {
        let fixture = harness.fixture();
        let runtime_guard = fixture.runtime();
        let runtime = runtime_guard.as_ref().expect("runtime is available");
        let persistence =
            crate::persistence::MessagePersistence::from_store(runtime.message_store());
        let local_user = [0x88; 32];
        persistence
            .insert_message(crate::persistence::MessageRecord {
                hash: &[0x66; 32],
                room: &[0xA1; 32],
                sender: &local_user,
                timestamp_ms: 1_700_000_001_500,
                kind: "text",
                body: "local zero-unread fixture",
                signed_bytes: None,
                local_user: &local_user,
            })
            .unwrap();
    }
    let rooms = harness.invoke("list_rooms", serde_json::json!({})).unwrap();
    let alpha = rooms.as_array().unwrap().iter().find(|room| room["id"] == ROOM_ID).unwrap();
    assert_eq!(alpha["unreadCount"], 0, "zero unread before mark_read");
    let previous = harness.invoke("mark_read", serde_json::json!({"request":{"conversationId":vec![0xA1;32]}})).unwrap();
    assert_eq!(previous, serde_json::json!(0));
    let rooms = harness.invoke("list_rooms", serde_json::json!({})).unwrap();
    let alpha = rooms.as_array().unwrap().iter().find(|room| room["id"] == ROOM_ID).unwrap();
    assert_eq!(alpha["unreadCount"], 0);
    let opened = harness.invoke("open_room", serde_json::json!({"conversationId": ROOM_ID})).unwrap();
    assert_eq!(opened["room"]["unreadCount"], 0);
}
