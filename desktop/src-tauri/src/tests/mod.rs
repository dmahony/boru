pub(crate) mod common;
mod ui_preferences_contract;

#[tokio::test]
async fn friend_lifecycle_commands_are_shared_with_production_handler() {
    // Constructing this concrete Wry handler type-checks production registration;
    // the mock harness then exercises the identical shared command expansion.
    let _production_handler = super::production_command_handler();

    let harness = common::Harness::new().await;
    let invitation = harness.invoke("create_peer_invitation", serde_json::json!({}));
    assert!(
        invitation.is_ok(),
        "create_peer_invitation should be registered by the shared handler: {invitation:?}"
    );
}
mod bridge_events_inbound_unread;

#[test]
fn send_message_bridge_json_uses_camel_case_contract() {
    let args: super::SendMessageArgs = serde_json::from_value(serde_json::json!({
        "request": {
            "idempotencyKey": "retry-1",
            "conversationId": vec![7; 32],
            "text": "hello",
            "threadTarget": null
        }
    })).expect("valid send_message contract request");
    assert_eq!(args.request.idempotency_key, "retry-1");
    assert_eq!(args.request.conversation_id, vec![7; 32]);
    let response = super::SendMessageResponse { event_id: 9, message_hash: "ab".into() };
    assert_eq!(serde_json::to_value(response).expect("serialize response"), serde_json::json!({"eventId": 9, "messageHash": "ab"}));
}

#[test]
fn mark_read_bridge_json_uses_camel_case_and_bare_numeric_response() {
    let request: super::MarkReadRequest = serde_json::from_value(serde_json::json!({
        "conversationId": vec![8; 32]
    })).expect("valid mark_read contract request");
    assert_eq!(request.conversation_id, vec![8; 32]);
    let response: u32 = 4;
    assert_eq!(serde_json::to_value(response).expect("serialize unread count"), serde_json::json!(4));
}

#[tokio::test]
async fn harness_invokes_commands_after_runtime_restart() {
    let mut harness = common::Harness::new().await;
    harness.restart().await;

    let bootstrap = harness.invoke("get_bootstrap", serde_json::json!({}));
    assert!(bootstrap.is_ok(), "get_bootstrap after restart: {bootstrap:?}");
    let page = harness.invoke(
        "get_messages_page",
        serde_json::json!({"conversationId": ROOM_ID, "cursor": null, "limit": 50, "requestId": "after-restart"}),
    );
    assert!(page.is_ok(), "get_messages_page after restart: {page:?}");
}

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
    // Preview comes from MessageStore's conversation_meta (the newest seeded
    // message), not from the snapshot projection, which carries no preview.
    assert_eq!(alpha["lastMessageSummary"], "msg-1200");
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

    // Grab the seams before the send so the recorder can be cleared first and
    // the same handles are used for the post-send assertions.
    let (session, message_store) = {
        let runtime = harness.runtime();
        let runtime = runtime.as_ref().expect("runtime available");
        (runtime.room_sender_session(), runtime.message_store())
    };
    let topic = boru_core::proto::TopicId::from_bytes([0xA1; 32]);
    session.clear_recorded_broadcasts();

    let request = serde_json::json!({"args":{"request":{"idempotencyKey":"integration-send-1","conversationId":vec![0xA1;32],"text":"command path test","threadTarget":null}}});
    let first = harness.invoke("send_message", request.clone());
    assert!(first.is_ok(), "first send should succeed: {first:?}");
    let receipt = first.unwrap();
    assert!(receipt["eventId"].as_u64().is_some(), "eventId must be u64: {receipt}");
    let message_hash = receipt["messageHash"].as_str().expect("messageHash string");
    assert_eq!(message_hash.len(), 64, "messageHash must be 64 hex chars");
    assert!(message_hash.bytes().all(|byte| byte.is_ascii_hexdigit()), "messageHash must be hexadecimal");

    let captures = session.recorded_broadcasts();
    let captured = captures.lock().unwrap();
    let conversation_captures: Vec<_> = captured.iter().filter(|(captured_topic, _)| *captured_topic == topic).collect();
    assert_eq!(conversation_captures.len(), 1, "expected exactly one broadcast for conversation");
    let broadcast_bytes = conversation_captures[0].1.clone();
    drop(captured);

    // The receipt hash identifies the *inner* `Message` (blake3 of its postcard
    // encoding), not the signed wire envelope, so hash the message the captured
    // broadcast actually carries. This proves the receipt describes exactly the
    // message that went out on the conversation topic.
    let (_sender, decoded, _sent_at) = boru_core::chat_core::SignedMessage::verify_and_decode(&broadcast_bytes)
        .expect("captured broadcast decodes as a verified signed message");
    let captured_hash: [u8; 32] = boru_core::chat_core::message_hash(&decoded);
    let captured_hash: String = captured_hash.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(captured_hash, message_hash, "receipt hash must identify the broadcast message");

    // Durable rows in `messages` are keyed by the *envelope* hash — the blake3
    // of the signed bytes that went on the wire (`repair_pending_text_projections`
    // inserts with `envelope_hash`), not the inner-message hash the receipt
    // reports. So locate the row by the captured broadcast's own hash and prove
    // the persisted bytes are byte-identical to what was broadcast.
    let envelope_hash = blake3::hash(&broadcast_bytes);
    let row = message_store
        .find_message_by_hash(envelope_hash.as_bytes())
        .unwrap()
        .expect("durable message row keyed by envelope hash");
    assert_eq!(row.body, "command path test");
    assert_eq!(
        row.signed_bytes.as_deref(),
        Some(broadcast_bytes.as_slice()),
        "persisted signed bytes must equal the broadcast bytes"
    );

    let second = harness.invoke("send_message", request);
    assert!(second.is_err(), "replayed idempotency key must conflict");
    let error = second.unwrap_err();
    assert!(error.contains("CONFLICT"), "expected CONFLICT-coded error: {error}");
    assert_eq!(session.recorded_broadcasts().lock().unwrap().iter().filter(|(captured_topic, _)| *captured_topic == topic).count(), 1, "conflict must not broadcast again");
    assert!(!error.contains("/home/") && !error.contains("secret_key"), "error leaked local details: {error}");
}

#[tokio::test]
async fn sent_message_survives_restart_and_appears_in_room_history() {
    let mut harness = common::Harness::new().await;
    let body = "persisted across runtime restart";
    let request = serde_json::json!({"args":{"request":{"idempotencyKey":"restart-history-send","conversationId":vec![0xA1;32],"text":body,"threadTarget":null}}});
    let receipt = harness.invoke("send_message", request).unwrap();
    assert!(receipt["eventId"].is_number());

    harness.restart().await;

    let page = harness.invoke(
        "get_messages_page",
        serde_json::json!({"conversationId": ROOM_ID, "cursor": null, "limit": 50, "requestId": "restart-history"}),
    ).unwrap();
    assert!(page["items"].as_array().unwrap().iter().any(|item| item["body"] == body), "sent body absent from page: {page}");
    let opened = harness.invoke("open_room", serde_json::json!({"conversationId": ROOM_ID})).unwrap();
    assert!(opened["messages"].as_array().unwrap().iter().any(|item| item["body"] == body), "sent body absent from open_room: {opened}");
}

#[tokio::test]
async fn mark_read_returns_prior_count_and_room_reads_remain_clear() {
    let harness = common::Harness::new().await;
    let previous = harness.invoke("mark_read", serde_json::json!({"request":{"conversationId":vec![0xA1;32]}})).unwrap();
    assert!(previous.is_null() || previous.as_u64().is_some());
    let rooms = harness.invoke("list_rooms", serde_json::json!({})).unwrap();
    let alpha = rooms.as_array().unwrap().iter().find(|room| room["id"] == ROOM_ID).unwrap();
    assert_eq!(alpha["unreadCount"], 0);
    let opened = harness.invoke("open_room", serde_json::json!({"conversationId": ROOM_ID})).unwrap();
    assert_eq!(opened["room"]["unreadCount"], 0);
}

/// The room pump must turn each inbound frame into exactly one persisted row and
/// exactly one pair of UI events, and must never do so twice for the same bytes.
///
/// `RoomSenderSession::join` needs a live gossip receiver, so this drives the
/// pump's frame path directly through the test seam; the loop around that path is
/// the only untested part and it does nothing except call through.
#[tokio::test]
async fn pump_ingest_persists_once_and_publishes_exactly_once_events() {
    let harness = common::Harness::new().await;
    let topic = [0xA1u8; 32];
    let (session, store, mut events) = {
        let runtime = harness.runtime();
        let runtime = runtime.as_ref().expect("runtime available");
        (
            runtime.room_sender_session(),
            runtime.message_store(),
            runtime.subscribe_ui_events(),
        )
    };

    // The fixture seeds 1,200 local-sender rows on this topic, so every assertion
    // below is relative to the state the runtime started with.
    let rows_before = store.count_messages_for_topic(&topic).expect("count seeded rows");
    let unread_before = store.get_unread_count(&topic).expect("read seeded unread").unwrap_or(0);

    let remote = iroh::SecretKey::from_bytes(&[0xC4; 32]);
    let message = boru_core::chat_core::Message::Message {
        text: "inbound pump frame".to_string(),
    };
    let frame = boru_core::chat_core::SignedMessage::sign_and_encode(&remote, &message)
        .expect("sign inbound frame");

    assert!(
        session
            .ingest_room_frame_for_test(topic, &frame)
            .expect("first ingest is not an error"),
        "a fresh frame must report that it inserted a row"
    );

    // Durable row keyed by the envelope hash, with the persisted bytes intact.
    let envelope_hash = blake3::hash(&frame);
    let row = store
        .find_message_by_hash(envelope_hash.as_bytes())
        .expect("lookup by envelope hash")
        .expect("pump persisted the inbound frame");
    assert_eq!(row.body, "inbound pump frame");
    assert_eq!(row.signed_bytes.as_deref(), Some(frame.as_ref()));
    assert_eq!(store.count_messages_for_topic(&topic).expect("count rows"), rows_before + 1);
    assert_eq!(
        store.get_unread_count(&topic).expect("read unread"),
        Some(unread_before + 1),
        "a remote sender increments unread exactly once"
    );

    // Replaying identical bytes is a duplicate, not an error: no row, no unread
    // increment, and no further events.
    assert!(
        !session
            .ingest_room_frame_for_test(topic, &frame)
            .expect("duplicate ingest is not an error"),
        "the second identical frame must be rejected by the exactly-once gate"
    );
    assert_eq!(store.count_messages_for_topic(&topic).expect("count rows"), rows_before + 1);
    assert_eq!(
        store.get_unread_count(&topic).expect("read unread"),
        Some(unread_before + 1),
        "a duplicate must not increment unread"
    );

    // Frames the pump ignores: undecodable payloads and room-doc markers.
    for ignored in [
        b"not a signed message".as_slice(),
        &[0xFE, 0x00][..],
        &[0xFF, 0x00][..],
    ] {
        assert!(
            !session
                .ingest_room_frame_for_test(topic, ignored)
                .expect("ignored frames are not errors"),
            "frame {ignored:?} must not insert a row"
        );
    }
    assert_eq!(store.count_messages_for_topic(&topic).expect("count rows"), rows_before + 1);
    assert_eq!(
        store.get_unread_count(&topic).expect("read unread"),
        Some(unread_before + 1),
        "ignored frames must not touch unread"
    );

    let mut inserted = Vec::new();
    let mut changed = Vec::new();
    let mut unread = Vec::new();
    while let Ok(event) = events.try_recv() {
        match event {
            boru_core::ui_events::UiEvent::MessageInserted { message_id } => inserted.push(message_id),
            boru_core::ui_events::UiEvent::ConversationChanged { conversation_id } => {
                changed.push(conversation_id)
            }
            boru_core::ui_events::UiEvent::UnreadChanged { room_id, unread_count } => {
                unread.push((room_id, unread_count))
            }
            _ => {}
        }
    }
    assert_eq!(inserted, vec![row.id], "exactly one MessageInserted, carrying the new row id");
    assert_eq!(changed, vec![topic], "exactly one ConversationChanged for the room");
    let persisted_unread = store.get_unread_count(&topic).expect("read persisted unread").unwrap_or(0);
    assert_eq!(unread, vec![(topic, persisted_unread)]);

    let runtime_guard = harness.runtime();
    let runtime = runtime_guard.as_ref().expect("runtime available");
    runtime.mark_read(&topic).expect("mark room read");
    assert_eq!(store.get_unread_count(&topic).expect("verify persisted clear"), Some(0));
    assert!(matches!(events.try_recv(), Ok(boru_core::ui_events::UiEvent::UnreadChanged { room_id, unread_count: 0 }) if room_id == topic));
    runtime.mark_read(&topic).expect("repeat mark read");
    assert!(events.try_recv().is_err(), "unchanged persisted unread count must not emit");
}

/// A real SQLite constraint failure must not leak UI events before commit.
#[tokio::test]
async fn pump_ingest_persist_failure_publishes_no_events() {
    let harness = common::Harness::new().await;
    let topic = [0xA1u8; 32];
    let (session, store, mut events) = {
        let runtime = harness.runtime();
        let runtime = runtime.as_ref().expect("runtime available");
        (
            runtime.room_sender_session(),
            runtime.message_store(),
            runtime.subscribe_ui_events(),
        )
    };
    store
        .fail_message_inserts_for_test()
        .expect("install deterministic SQLite failure trigger");

    let remote = iroh::SecretKey::from_bytes(&[0xD4; 32]);
    let message = boru_core::chat_core::Message::Message {
        text: "must not publish".to_string(),
    };
    let frame = boru_core::chat_core::SignedMessage::sign_and_encode(&remote, &message)
        .expect("sign inbound frame");

    assert!(
        session.ingest_room_frame_for_test(topic, &frame).is_err(),
        "the forced SQLite error must be returned by the real ingest path"
    );
    assert!(
        events.try_recv().is_err(),
        "neither MessageInserted nor ConversationChanged may publish on persistence failure"
    );
}

#[tokio::test]
async fn accepting_friend_persists_and_subscribes_direct_conversation_without_opening_it() {
    let harness = common::Harness::new().await;
    let peer = iroh::SecretKey::from_bytes(&[0xD0; 32]).public();
    let request_id = {
        let runtime_guard = harness.runtime();
        let runtime = runtime_guard.as_ref().expect("runtime available");
        let mut requests = boru_core::friend_request::FriendRequestStore::load(runtime.data_dir()).expect("load friend requests");
        let id = requests.send_request(peer.to_string(), runtime.endpoint().id().to_string(), None).expect("seed incoming request").id;
        requests.save().expect("save incoming request");
        id
    };
    let session = {
        let runtime_guard = harness.runtime();
        runtime_guard.as_ref().expect("runtime available").room_sender_session()
    };
    harness.invoke("accept_friend_request", serde_json::json!({"args":{"requestId":request_id}})).expect("accept peer relationship");
    let local = {
        let runtime_guard = harness.runtime();
        iroh::PublicKey::from_bytes(runtime_guard.as_ref().unwrap().endpoint().id().as_bytes()).unwrap()
    };
    let topic = boru_core::contact::direct_topic(&local, &peer);
    let snapshot = harness.invoke("get_bootstrap", serde_json::json!({})).expect("load bootstrap");
    assert!(snapshot["direct_messages"].as_array().unwrap().iter().any(|dm| dm["id"] == topic.to_string()), "accepted DM missing from snapshot");
    let recorded = session.recorded_join_bootstrap();
    let recorded = recorded.lock().unwrap();
    assert!(recorded.iter().any(|(joined, bootstrap)| *joined == topic && bootstrap == &vec![peer]), "acceptance must subscribe to the canonical topic with only the friend as bootstrap: {recorded:?}");
}

struct AbortForwardersOnDrop(Vec<tauri::async_runtime::JoinHandle<()>>);

impl Drop for AbortForwardersOnDrop {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

#[tokio::test]
async fn received_friend_acceptance_materializes_and_subscribes_without_opening_it() {
    let harness = common::Harness::new().await;
    let peer_secret = iroh::SecretKey::from_bytes(&[0xD3; 32]);
    let peer = peer_secret.public();
    let runtime_state = harness.runtime_state();
    let event_receivers = {
        let guard = runtime_state.lock().expect("runtime lock");
        let runtime = guard.as_ref().expect("runtime available");
        super::subscribe_runtime_event_receivers(runtime)
    };
    let _forwarders = AbortForwardersOnDrop(super::spawn_runtime_event_forwarders(
        harness.app_handle(),
        event_receivers,
    ));
    {
        let guard = runtime_state.lock().expect("runtime lock");
        let runtime = guard.as_ref().expect("runtime available");
        let mut requests = boru_core::friend_request::FriendRequestStore::load(runtime.data_dir())
            .expect("load outgoing requests");
        requests
            .send_request(
                runtime.endpoint().id().to_string(),
                peer.to_string(),
                None,
            )
            .expect("seed pending outgoing request");
        requests.save().expect("persist pending outgoing request");
        let accepted = boru_core::contact::SignedContactMessage::sign(
            &peer_secret,
            &boru_core::contact::ContactAction::FriendRequestAccepted,
        )
        .expect("sign friend acceptance");
        assert_eq!(
            boru_core::contact_control::apply_received_control(
                runtime.storage(),
                runtime.data_dir(),
                runtime.endpoint().id(),
                peer,
                &accepted,
            )
            .expect("apply received friend acceptance"),
            boru_core::contact_control::ContactControlResult::Applied
        );
        runtime
            .publish_ui_event(boru_core::ui_events::UiEvent::FriendsListChanged)
            .expect("publish received friend acceptance event");
    }
    let topic = {
        let guard = harness.runtime();
        let runtime = guard.as_ref().expect("runtime available");
        boru_core::contact::direct_topic(
            &iroh::PublicKey::from_bytes(runtime.endpoint().id().as_bytes()).unwrap(),
            &peer,
        )
    };
    let (session, store) = {
        let guard = harness.runtime();
        let runtime = guard.as_ref().expect("runtime available");
        (runtime.room_sender_session(), runtime.message_store())
    };
    let recorder = session.recorded_join_bootstrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let joined = recorder
                .lock()
                .expect("join recorder lock")
                .iter()
                .any(|(joined, bootstrap)| *joined == topic && bootstrap == &vec![peer]);
            if joined {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("received acceptance event must trigger recipient subscription");

    let snapshot = harness
        .invoke("get_bootstrap", serde_json::json!({}))
        .expect("load recipient bootstrap");
    assert!(
        snapshot["direct_messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|conversation| conversation["id"] == topic.to_string()),
        "received acceptance must materialize the recipient DM before it is opened"
    );

    let body = "recipient received before opening chat";
    let frame = boru_core::chat_core::SignedMessage::sign_and_encode(
        &peer_secret,
        &boru_core::chat_core::Message::Message { text: body.into() },
    )
    .expect("sign inbound peer message");
    let before = store
        .count_messages_for_topic(topic.as_bytes())
        .expect("count initial recipient rows");
    assert!(
        session
            .ingest_room_frame_for_test(*topic.as_bytes(), &frame)
            .expect("ingest inbound DM through the room pump path")
    );
    let page = harness
        .invoke(
            "get_messages_page",
            serde_json::json!({
                "conversationId": topic.to_string(),
                "cursor": null,
                "limit": 50,
                "requestId": "received-acceptance-before-open",
            }),
        )
        .expect("query recipient history before opening the conversation");
    assert!(
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["body"] == body),
        "signed inbound message must be visible before opening the conversation"
    );
    let hash = blake3::hash(&frame);
    let persisted = store
        .find_message_by_hash(hash.as_bytes())
        .expect("find recipient message row")
        .expect("signed inbound message persisted in SQLite");
    assert_eq!(persisted.body, body);
    assert_eq!(
        store.count_messages_for_topic(topic.as_bytes()).unwrap(),
        before + 1
    );
}

#[tokio::test]
async fn start_direct_message_persists_accepted_conversation_for_open_room() {
    let harness = common::Harness::new().await;
    let peer = iroh::SecretKey::from_bytes(&[0xD1; 32]).public();
    let request_id = {
        let runtime_guard = harness.runtime();
        let runtime = runtime_guard.as_ref().expect("runtime available");
        let mut requests = boru_core::friend_request::FriendRequestStore::load(runtime.data_dir()).expect("load friend requests");
        let id = requests.send_request(peer.to_string(), runtime.endpoint().id().to_string(), None).expect("seed incoming request").id;
        requests.save().expect("save incoming request");
        id
    };
    harness.invoke("accept_friend_request", serde_json::json!({"args":{"requestId":request_id}})).expect("accept peer relationship");
    let topic = harness.invoke("start_direct_message", serde_json::json!({"request":{"peerId":peer.to_string()}})).expect("start accepted direct message").as_str().expect("topic string").to_owned();
    let opened = harness.invoke("open_room", serde_json::json!({"conversationId":topic}));
    assert!(opened.is_ok(), "newly started DM should open: {opened:?}");
    let snapshot = harness.invoke("get_bootstrap", serde_json::json!({})).unwrap();
    assert!(snapshot["direct_messages"].as_array().unwrap().iter().any(|dm| dm["id"] == topic), "started DM missing from snapshot: {snapshot}");
}

#[tokio::test]
async fn direct_topic_join_bootstraps_to_the_authorized_friend() {
    use std::str::FromStr;
    let harness = common::Harness::new().await;
    let peer = iroh::SecretKey::from_bytes(&[0xD2; 32]).public();
    let request_id = {
        let runtime_guard = harness.runtime();
        let runtime = runtime_guard.as_ref().expect("runtime available");
        let mut requests = boru_core::friend_request::FriendRequestStore::load(runtime.data_dir()).expect("load friend requests");
        let id = requests.send_request(peer.to_string(), runtime.endpoint().id().to_string(), None).expect("seed incoming request").id;
        requests.save().expect("save incoming request");
        id
    };
    harness.invoke("accept_friend_request", serde_json::json!({"args":{"requestId":request_id}})).expect("accept peer relationship");
    let topic_string = harness
        .invoke("start_direct_message", serde_json::json!({"request":{"peerId":peer.to_string()}}))
        .expect("start accepted direct message")
        .as_str()
        .expect("topic string")
        .to_owned();
    let topic = boru_core::proto::TopicId::from_str(&topic_string).expect("topic id");
    let session = {
        let runtime_guard = harness.runtime();
        runtime_guard.as_ref().expect("runtime available").room_sender_session()
    };

    let opened = harness.invoke("open_room", serde_json::json!({"conversationId":topic_string}));
    assert!(opened.is_ok(), "accepted direct room should open: {opened:?}");
    let recorded = session.recorded_join_bootstrap();
    let recorded = recorded.lock().unwrap();
    let (_, bootstrap) = recorded
        .iter()
        .find(|(joined_topic, _)| *joined_topic == topic)
        .expect("direct topic must be joined");
    assert_eq!(bootstrap, &vec![peer], "direct join must bootstrap to the authorized friend only");
}

#[tokio::test]
async fn direct_message_send_joins_with_authorized_friend_bootstrap_when_not_yet_open() {
    use std::str::FromStr;
    let harness = common::Harness::new().await;
    let peer = iroh::SecretKey::from_bytes(&[0xD3; 32]).public();
    let request_id = {
        let runtime_guard = harness.runtime();
        let runtime = runtime_guard.as_ref().expect("runtime available");
        let mut requests = boru_core::friend_request::FriendRequestStore::load(runtime.data_dir()).expect("load friend requests");
        let id = requests.send_request(peer.to_string(), runtime.endpoint().id().to_string(), None).expect("seed incoming request").id;
        requests.save().expect("save incoming request");
        id
    };
    harness.invoke("accept_friend_request", serde_json::json!({"args":{"requestId":request_id}})).expect("accept peer relationship");
    let topic_string = harness
        .invoke("start_direct_message", serde_json::json!({"request":{"peerId":peer.to_string()}}))
        .expect("start accepted direct message")
        .as_str()
        .expect("topic string")
        .to_owned();
    let topic = boru_core::proto::TopicId::from_str(&topic_string).expect("topic id");
    let session = {
        let runtime_guard = harness.runtime();
        runtime_guard.as_ref().expect("runtime available").room_sender_session()
    };

    let sent = harness.invoke(
        "send_message",
        serde_json::json!({"args":{"request":{"idempotencyKey":"dm-bootstrap-send-1","conversationId":topic.as_bytes(),"text":"hello friend","threadTarget":null}}}),
    );
    assert!(sent.is_ok(), "first DM send should succeed: {sent:?}");
    let recorded = session.recorded_join_bootstrap();
    let recorded = recorded.lock().unwrap();
    let (_, bootstrap) = recorded
        .iter()
        .find(|(joined_topic, _)| *joined_topic == topic)
        .expect("send must join the direct topic");
    assert_eq!(bootstrap, &vec![peer], "send join must bootstrap to the authorized friend only");
}

#[tokio::test]
async fn direct_topic_join_is_rejected_for_a_non_friend_conversation() {
    use std::str::FromStr;
    let harness = common::Harness::new().await;
    let stranger = iroh::SecretKey::from_bytes(&[0xD4; 32]).public();
    let (topic_string, session) = {
        let runtime_guard = harness.runtime();
        let runtime = runtime_guard.as_ref().expect("runtime available");
        let local = iroh::PublicKey::from_bytes(runtime.endpoint().id().as_bytes()).expect("local identity");
        let topic = boru_core::contact::direct_topic(&local, &stranger);
        let mut conversations = runtime.conversations();
        conversations.upsert(boru_core::conversations::ConversationEntry::new(topic, stranger.to_string(), stranger.to_string()));
        conversations.save_to_sqlite(runtime.storage()).expect("persist direct entry");
        (topic.to_string(), runtime.room_sender_session())
    };
    session.recorded_join_bootstrap().lock().unwrap().clear();
    let topic = boru_core::proto::TopicId::from_str(&topic_string).expect("topic id");
    let opened = harness.invoke("open_room", serde_json::json!({"conversationId":topic_string}));
    assert!(opened.is_err(), "direct room without a friend relationship must be rejected: {opened:?}");
    assert!(
        session.recorded_join_bootstrap().lock().unwrap().iter().all(|(joined_topic, _)| *joined_topic != topic),
        "unauthorized direct topic must never be joined or bootstrapped"
    );
}

#[tokio::test]
async fn friend_lifecycle_commands_enforce_blocking_and_typed_errors() {
    let harness = common::Harness::new().await;
    let peer_id = iroh::SecretKey::from_bytes(&[0xC4; 32]).public().to_string();

    let (incoming_accept_id, incoming_decline_id) = {
        let runtime_guard = harness.runtime();
        let runtime = runtime_guard.as_ref().expect("runtime available");
        let local_id = runtime.endpoint().id().to_string();
        let mut requests = boru_core::friend_request::FriendRequestStore::load(runtime.data_dir())
            .expect("load fixture friend requests");
        let accept_peer = iroh::SecretKey::from_bytes(&[0xC5; 32]).public().to_string();
        let decline_peer = iroh::SecretKey::from_bytes(&[0xC6; 32]).public().to_string();
        let accept_id = requests
            .send_request(accept_peer, local_id.clone(), Some("accept fixture".into()))
            .expect("seed incoming request to accept")
            .id;
        let decline_id = requests
            .send_request(decline_peer, local_id.clone(), Some("decline fixture".into()))
            .expect("seed incoming request to decline")
            .id;
        requests.save().expect("persist incoming request fixtures");
        (accept_id, decline_id)
    };

    let accepted = harness.invoke(
        "accept_friend_request",
        serde_json::json!({"args":{"requestId":incoming_accept_id.clone()}}),
    );
    assert!(accepted.is_ok(), "valid incoming request should be accepted: {accepted:?}");
    let accepted = accepted.expect("acceptance response");
    assert_eq!(accepted["persisted"], true);
    assert_eq!(accepted["delivery"], "failed");
    assert!(accepted["transportError"].as_str().is_some());
    let declined = harness.invoke(
        "decline_friend_request",
        serde_json::json!({"args":{"requestId":incoming_decline_id.clone()}}),
    );
    assert!(declined.is_ok(), "valid incoming request should be declined: {declined:?}");

    {
        let runtime_guard = harness.runtime();
        let runtime = runtime_guard.as_ref().expect("runtime available");
        let requests = boru_core::friend_request::FriendRequestStore::load(runtime.data_dir())
            .expect("reload persisted friend requests");
        assert_eq!(
            requests.get(&incoming_accept_id).unwrap().status,
            boru_core::friend_request::FriendRequestStatus::Accepted
        );
        assert_eq!(
            requests.get(&incoming_decline_id).unwrap().status,
            boru_core::friend_request::FriendRequestStatus::Declined
        );
        let friends = boru_core::friends::FriendsStore::try_load_from_sqlite(
            runtime.storage(),
            runtime.data_dir(),
        )
        .expect("reload persisted relationships");
        let accepted_peer = iroh::SecretKey::from_bytes(&[0xC5; 32]).public().to_string();
        let declined_peer = iroh::SecretKey::from_bytes(&[0xC6; 32]).public().to_string();
        assert_eq!(
            friends
                .get(&boru_core::friends::FriendId::new(accepted_peer))
                .unwrap()
                .relationship,
            boru_core::friends::FriendRelationship::Friends
        );
        assert_eq!(
            friends
                .get(&boru_core::friends::FriendId::new(declined_peer))
                .unwrap()
                .relationship,
            boru_core::friends::FriendRelationship::NotFriend
        );
    }

    let request = harness.invoke(
        "friend_request",
        serde_json::json!({"args":{"peerId":peer_id,"message":"hello"}}),
    );
    assert!(request.is_ok(), "outgoing request should succeed: {request:?}");

    let block = harness.invoke(
        "block_friend",
        serde_json::json!({"args":{"peerId":peer_id}}),
    );
    assert!(block.is_ok(), "blocking the peer should succeed: {block:?}");

    let blocked_request = harness.invoke(
        "friend_request",
        serde_json::json!({"args":{"peerId":peer_id,"message":"must fail"}}),
    );
    let error = blocked_request.expect_err("blocked peer must be rejected server-side");
    assert!(error.contains("BLOCKED_PEER"), "expected BLOCKED_PEER, got {error}");

    let invalid_identity = harness.invoke(
        "friend_request",
        serde_json::json!({"args":{"peerId":"not-an-endpoint-id","message":null}}),
    );
    let error = invalid_identity.expect_err("malformed peer identity must be rejected");
    assert!(error.contains("INVALID_IDENTITY"), "expected INVALID_IDENTITY, got {error}");

    let invalid_state = harness.invoke(
        "accept_friend_request",
        serde_json::json!({"args":{"requestId":"missing-request"}}),
    );
    let error = invalid_state.expect_err("missing request must be rejected");
    assert!(error.contains("INVALID_STATE"), "expected INVALID_STATE, got {error}");

    let corrupt_peer = iroh::SecretKey::from_bytes(&[0xC7; 32]).public().to_string();
    {
        let runtime_guard = harness.runtime();
        let runtime = runtime_guard.as_ref().expect("runtime available");
        runtime
            .storage()
            .kv_set("friends", "not valid friends JSON")
            .expect("corrupt the authorization record for this isolated fixture");
    }
    let corrupt_store_request = harness.invoke(
        "friend_request",
        serde_json::json!({"args":{"peerId":corrupt_peer,"message":"must fail closed"}}),
    );
    let error = corrupt_store_request
        .expect_err("corrupt SQLite authorization state must fail closed");
    assert!(
        error.contains("DB_ERROR"),
        "expected typed DB_ERROR, got {error}"
    );
}

fn invitation_uri(peer: iroh::PublicKey, display_name: &str) -> String {
    boru_core::peer_invitation::PeerInvitation::builder()
        .peer_id(peer)
        .display_name(display_name)
        .build()
        .to_uri()
        .expect("encode peer invitation")
}

#[tokio::test]
async fn accepted_friend_request_signs_runtime_bound_control() {
    let harness = common::Harness::new().await;
    let peer = iroh::SecretKey::from_bytes(&[0xC8; 32]).public();
    let (runtime_id, prepared) = {
        let runtime_guard = harness.runtime();
        let runtime = runtime_guard.as_ref().expect("runtime available");
        let runtime_id = runtime.endpoint().id();
        let mut requests = boru_core::friend_request::FriendRequestStore::load(runtime.data_dir())
            .expect("load fixture friend requests");
        let request_id = requests
            .send_request(peer.to_string(), runtime_id.to_string(), Some("accept me".into()))
            .expect("seed incoming request")
            .id;
        requests.save().expect("persist incoming request");
        let prepared = crate::prepare_friend_request_acceptance(runtime, &request_id)
            .expect("prepare and persist acceptance");
        (runtime_id, prepared)
    };

    assert_eq!(prepared.peer, peer);
    let (signer, action) = boru_core::contact::SignedContactMessage::verify(
        &prepared.signed_payload,
        None,
    )
    .expect("acceptance control signature verifies");
    assert_eq!(signer, runtime_id, "acceptance must use the active profile key");
    assert!(matches!(
        action,
        boru_core::contact::ContactAction::FriendRequestAccepted
    ));

    let response = harness
        .invoke("get_peer_profile", serde_json::json!({"request":{"peerId":peer.to_string()}}))
        .expect("profile query after acceptance");
    assert_eq!(response["relationship"], "friends");
}

#[tokio::test]
async fn friend_request_list_exposes_pending_rows_and_profile_exposes_acceptance() {
    let harness = common::Harness::new().await;
    let incoming_peer = iroh::SecretKey::from_bytes(&[0xD1; 32]).public();
    let outgoing_peer = iroh::SecretKey::from_bytes(&[0xD2; 32]).public();
    let incoming_id = {
        let runtime_guard = harness.runtime();
        let runtime = runtime_guard.as_ref().expect("runtime available");
        let local = runtime.endpoint().id().to_string();
        let mut requests = boru_core::friend_request::FriendRequestStore::load(runtime.data_dir())
            .expect("load fixture friend requests");
        let incoming_id = requests
            .send_request(incoming_peer.to_string(), local.clone(), Some("hello".into()))
            .expect("seed incoming request")
            .id;
        requests
            .send_request(local, outgoing_peer.to_string(), None)
            .expect("seed outgoing request");
        requests.save().expect("persist request fixtures");
        incoming_id
    };

    let pending = harness
        .invoke("list_friend_requests", serde_json::json!({}))
        .expect("list pending requests");
    assert_eq!(pending.as_array().expect("request array").len(), 2);
    for row in pending.as_array().expect("request array") {
        let keys = row
            .as_object()
            .expect("request row object")
            .keys()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            keys,
            ["createdAtUnixMs", "direction", "message", "peerId", "requestId"]
                .into_iter()
                .collect()
        );
        assert_eq!(row["status"], serde_json::Value::Null);
    }

    let accepted = harness
        .invoke(
            "accept_friend_request",
            serde_json::json!({"args":{"requestId":incoming_id}}),
        )
        .expect("accept pending incoming request");
    assert_eq!(accepted["persisted"], true);
    assert_eq!(accepted["delivery"], "failed");

    let remaining = harness
        .invoke("list_friend_requests", serde_json::json!({}))
        .expect("list after acceptance");
    let rows = remaining.as_array().expect("request array");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["direction"], "outgoing");
    assert_eq!(rows[0]["peerId"], outgoing_peer.to_string());
    let profile = harness
        .invoke(
            "get_peer_profile",
            serde_json::json!({"request":{"peerId":incoming_peer.to_string()}}),
        )
        .expect("query accepted peer relationship");
    assert_eq!(profile["relationship"], "friends");
}

#[tokio::test]
async fn accept_invitation_persists_signed_request_before_unavailable_transport() {
    let harness = common::Harness::new().await;
    let peer = iroh::SecretKey::from_bytes(&[0xB4; 32]).public();
    let uri = invitation_uri(peer, "Inviting Peer");

    let response = harness
        .invoke(
            "accept_invitation",
            serde_json::json!({"args":{"invitation": uri.clone()}}),
        )
        .expect("a validated invitation is accepted");

    assert_eq!(response["outcome"], "requestSent");
    assert_eq!(
        response["persisted"],
        serde_json::json!(true),
        "SQLite commit precedes transport"
    );
    assert_eq!(response["peerId"], peer.to_string());
    // The hermetic fixture has no whisper actor, so the transport attempt must
    // fail *after* persistence and be reported distinctly from it.
    assert_eq!(response["delivery"], "failed");
    assert!(
        response["transportError"].as_str().is_some_and(|message| message.contains("whisper")),
        "expected an explicit transport error, got {response}"
    );
    let request_id = response["requestId"].as_str().expect("request id").to_owned();

    {
        let runtime_guard = harness.runtime();
        let runtime = runtime_guard.as_ref().expect("runtime available");

        let requests = boru_core::friend_request::FriendRequestStore::load(runtime.data_dir())
            .expect("reload durable requests");
        let request = requests.get(&request_id).expect("durable pending request");
        assert_eq!(
            request.status,
            boru_core::friend_request::FriendRequestStatus::Pending
        );
        assert_eq!(request.recipient, peer.to_string());

        let mut requests = requests.clone();
        let signed = requests
            .take_pending_signed_message(&request_id)
            .expect("signed bytes are durable under the request id");
        let (from, action) = boru_core::contact::SignedContactMessage::verify(&signed, None)
            .expect("signed payload verifies");
        assert_eq!(
            from,
            runtime.endpoint().id(),
            "signing must bind to the identity this runtime started"
        );
        assert!(matches!(
            action,
            boru_core::contact::ContactAction::FriendRequest { .. }
        ));

        let friends = boru_core::friends::FriendsStore::try_load_from_sqlite(
            runtime.storage(),
            runtime.data_dir(),
        )
        .expect("reload durable relationships");
        assert_eq!(
            friends
                .get(&boru_core::friends::FriendId::from_public_key(peer))
                .expect("durable peer record")
                .relationship,
            boru_core::friends::FriendRelationship::NotFriend,
            "an outbound invitation must not establish friendship"
        );

        assert!(
            !runtime.data_dir().join("pending_pairings.json").exists(),
            "the SQLite-first path must not write the pending pairing sidecar"
        );
    }

    // Replaying the same invitation must not create or re-send anything.
    let repeat = harness
        .invoke(
            "accept_invitation",
            serde_json::json!({"args":{"invitation": uri}}),
        )
        .expect("replayed invitation is idempotent");
    assert_eq!(repeat["outcome"], "existingOutgoingRequest");
    assert_eq!(repeat["requestId"], request_id);
    assert_eq!(repeat["delivery"], "notRequired");
}

#[tokio::test]
async fn accept_invitation_rejects_invalid_self_and_blocked_input() {
    let harness = common::Harness::new().await;

    let malformed = harness
        .invoke(
            "accept_invitation",
            serde_json::json!({"args":{"invitation":"boru-chat://pair/not-a-payload"}}),
        )
        .expect_err("malformed invitation must be rejected");
    assert!(malformed.contains("INVALID_PARAM"), "got {malformed}");

    let local = {
        let runtime_guard = harness.runtime();
        let runtime = runtime_guard.as_ref().expect("runtime available");
        runtime.endpoint().id()
    };
    let self_uri = invitation_uri(local, "Me");
    let self_error = harness
        .invoke(
            "accept_invitation",
            serde_json::json!({"args":{"invitation": self_uri}}),
        )
        .expect_err("self invitation must be rejected");
    assert!(self_error.contains("INVALID_PARAM"), "got {self_error}");

    let blocked_peer = iroh::SecretKey::from_bytes(&[0xB5; 32]).public();
    {
        let runtime_guard = harness.runtime();
        let runtime = runtime_guard.as_ref().expect("runtime available");
        let mut friends = boru_core::friends::FriendsStore::empty_at(runtime.data_dir());
        friends.set_relationship(
            boru_core::friends::FriendId::from_public_key(blocked_peer),
            boru_core::friends::FriendRelationship::Blocked,
        );
        friends
            .save_to_sqlite(runtime.storage())
            .expect("persist blocked relationship");
    }
    let blocked_uri = invitation_uri(blocked_peer, "Blocked Peer");
    let blocked_error = harness
        .invoke(
            "accept_invitation",
            serde_json::json!({"args":{"invitation": blocked_uri}}),
        )
        .expect_err("blocked peer must be rejected");
    assert!(blocked_error.contains("BLOCKED_PEER"), "got {blocked_error}");
}

#[tokio::test]
async fn accepted_direct_message_is_persisted_and_visible_before_open_and_after_restart() {
    let mut harness = common::Harness::new().await;
    let peer_secret = iroh::SecretKey::from_bytes(&[0xE1; 32]);
    let peer = peer_secret.public();
    let request_id = {
        let guard = harness.runtime();
        let runtime = guard.as_ref().expect("runtime available");
        let mut requests = boru_core::friend_request::FriendRequestStore::load(runtime.data_dir())
            .expect("load friend requests");
        let id = requests
            .send_request(peer.to_string(), runtime.endpoint().id().to_string(), None)
            .expect("seed incoming request")
            .id;
        requests.save().expect("save incoming request");
        id
    };
    harness
        .invoke("accept_friend_request", serde_json::json!({"args":{"requestId":request_id}}))
        .expect("accept the peer before receiving its DM");

    let (topic, session, store) = {
        let guard = harness.runtime();
        let runtime = guard.as_ref().expect("runtime available");
        let local = iroh::PublicKey::from_bytes(runtime.endpoint().id().as_bytes()).unwrap();
        let topic = boru_core::contact::direct_topic(&local, &peer);
        (
            topic,
            runtime.room_sender_session(),
            runtime.message_store(),
        )
    };
    let body = "recipient received before opening chat";
    let frame = boru_core::chat_core::SignedMessage::sign_and_encode(
        &peer_secret,
        &boru_core::chat_core::Message::Message { text: body.into() },
    )
    .expect("sign peer message");
    let before = store.count_messages_for_topic(topic.as_bytes()).expect("count initial rows");
    assert!(session.ingest_room_frame_for_test(*topic.as_bytes(), &frame).expect("ingest inbound DM"));

    // Do not call open_room: the untouched recipient-side projection and history
    // query must already expose the newly persisted conversation/message.
    let bootstrap = harness.invoke("get_bootstrap", serde_json::json!({})).expect("bootstrap snapshot");
    assert!(bootstrap["direct_messages"].as_array().unwrap().iter().any(|dm| dm["id"] == topic.to_string()));
    let page = harness.invoke("get_messages_page", serde_json::json!({
        "conversationId": topic.to_string(), "cursor": null, "limit": 50, "requestId": "dm-before-open"
    })).expect("page before opening conversation");
    assert!(page["items"].as_array().unwrap().iter().any(|item| item["body"] == body), "message not visible before opening: {page}");
    let hash = blake3::hash(&frame);
    let persisted = store.find_message_by_hash(hash.as_bytes()).unwrap().expect("recipient SQLite row");
    assert_eq!(persisted.body, body);
    assert_eq!(store.count_messages_for_topic(topic.as_bytes()).unwrap(), before + 1);

    assert!(!session.ingest_room_frame_for_test(*topic.as_bytes(), &frame).unwrap(), "duplicate frame rejected");
    assert_eq!(store.count_messages_for_topic(topic.as_bytes()).unwrap(), before + 1);
    drop(store);
    drop(session);
    harness.restart().await;

    let page = harness.invoke("get_messages_page", serde_json::json!({
        "conversationId": topic.to_string(), "cursor": null, "limit": 50, "requestId": "dm-after-restart"
    })).expect("history after restart");
    assert!(page["items"].as_array().unwrap().iter().any(|item| item["body"] == body), "inbound DM absent after restart: {page}");
}
