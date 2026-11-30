//! Room lifecycle proofs for the shared desktop facade.
//!
//! These tests exercise the three claims the facade makes in
//! `crate::room_lifecycle` against live runtime state (SQLite + two real gossip
//! endpoints on a local test relay) instead of hand-built snapshots:
//!
//! 1. `create_room` → `join_by_ticket` membership survives a runtime restart
//!    on the same data directory, and the room is still joinable afterwards.
//! 2. `leave_room` really unsubscribes (no ghost receiver on a later
//!    broadcast), removes the persisted membership row, and re-joining works.
//! 3. `directory_query` reads the runtime-owned directory that the
//!    advertisement ingestion seam populates — not a caller-supplied snapshot —
//!    and returns the live fields the UI renders.
//!
//! No display, no external network: every endpoint is bound with
//! `presets::Minimal` against an in-process relay and resolved through a
//! shared `MemoryLookup`, matching `tests/room_e2e.rs`.

#![cfg(feature = "net")]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use boru_core::chat_core::{Message, SignedMessage};
use boru_core::control_plane::advertisement::{AdvertisementAuth, PublicRoomAdvertisement};
use boru_core::desktop_runtime::{DesktopRuntime, DesktopRuntimeHandles, DesktopRuntimeParts};
use boru_core::public_room::{public_lobby_topic, PublicNetwork};
use boru_core::room_lifecycle::{create_room, directory_query, join_by_ticket, leave_room};
use boru_core::storage::Storage;
use boru_core::TopicId;
use iroh::{
    address_lookup::memory::MemoryLookup, endpoint::presets, tls::CaTlsConfig, Endpoint, RelayMode,
    SecretKey,
};

/// A started runtime plus the handles that must outlive it.
struct Peer {
    runtime: DesktopRuntime,
    _handles: DesktopRuntimeHandles,
}

/// Bind a loopback peer endpoint and register a shared address lookup.
async fn bind_peer(relay_map: iroh::RelayMap, memory: &MemoryLookup) -> (Endpoint, SecretKey) {
    let secret_key = SecretKey::generate();
    let endpoint = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Custom(relay_map))
        .secret_key(secret_key.clone())
        .ca_tls_config(CaTlsConfig::insecure_skip_verify())
        .bind()
        .await
        .expect("peer endpoint binds");
    endpoint
        .address_lookup()
        .expect("preset exposes an address lookup")
        .add(memory.clone());
    endpoint.online().await;
    (endpoint, secret_key)
}

/// Start a headless runtime over an already-bound endpoint and data directory.
async fn start_peer(data_dir: &std::path::Path, endpoint: Endpoint, secret_key: SecretKey) -> Peer {
    let parts = DesktopRuntimeParts {
        endpoint,
        secret_key,
        storage: Arc::new(Storage::open(data_dir).expect("storage opens")),
        data_dir: data_dir.to_path_buf(),
        friends: boru_core::friends::FriendsStore::empty_at(data_dir),
        file_offer_registry: Arc::new(Mutex::new(boru_core::file_offer::FileOfferRegistry::new())),
        transfer_store: Arc::new(boru_core::transfer_state_projection::TransferStateStore::new(16)),
        outbound_item_labels: Arc::new(Mutex::new(HashMap::new())),
    };
    let (runtime, handles) = DesktopRuntime::start_with(parts)
        .await
        .expect("headless runtime starts");
    Peer {
        runtime,
        _handles: handles,
    }
}

/// Encode one signed text message exactly as the production send path does.
fn signed_text(secret_key: &SecretKey, text: &str) -> Vec<u8> {
    SignedMessage::sign_and_encode(
        secret_key,
        &Message::Message {
            text: text.to_string(),
        },
    )
    .expect("signed message encodes")
    .to_vec()
}

/// Broadcast `text` to `topic` until `receiver` has persisted at least
/// `expected` messages, or panic after `attempts` tries.
///
/// A single broadcast into a freshly formed mesh can land before neighbours
/// are wired, so this mirrors the production outbox retry rather than assuming
/// first-send delivery.
async fn broadcast_until_persisted(
    sender: &DesktopRuntime,
    sender_key: &SecretKey,
    topic: &TopicId,
    text: &str,
    receiver: &DesktopRuntime,
    expected: usize,
    attempts: usize,
) {
    let topic_bytes = *topic.as_bytes();
    for attempt in 1..=attempts {
        sender
            .room_sender_session()
            .broadcast(topic_bytes, signed_text(sender_key, text))
            .await
            .expect("broadcast accepted");
        for _ in 0..20 {
            let count = receiver
                .message_store()
                .count_messages_for_topic(&topic_bytes)
                .expect("message count query");
            if count >= expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        eprintln!("broadcast attempt {attempt} not persisted yet; retrying");
    }
    panic!("message {text:?} was never persisted on the receiving runtime");
}

/// Proof 1 — membership minted through the facade survives a runtime restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn room_membership_survives_restart_and_room_stays_joinable() {
    let (relay_map, relay_url, _relay_guard) = iroh::test_utils::run_relay_server()
        .await
        .expect("in-process relay starts");
    let memory = MemoryLookup::new();
    let (ep_a, key_a) = bind_peer(relay_map.clone(), &memory).await;
    let (ep_b, key_b) = bind_peer(relay_map.clone(), &memory).await;

    let dir_a = tempfile::tempdir().expect("temp data dir A");
    let dir_b = tempfile::tempdir().expect("temp data dir B");
    let mut a = start_peer(dir_a.path(), ep_a, key_a.clone()).await;
    let b = start_peer(dir_b.path(), ep_b.clone(), key_b.clone()).await;

    memory.add_endpoint_info(
        a.runtime
            .endpoint()
            .addr()
            .with_relay_url(relay_url.clone()),
    );
    memory.add_endpoint_info(
        b.runtime
            .endpoint()
            .addr()
            .with_relay_url(relay_url.clone()),
    );

    let a_id = a.runtime.endpoint().id();
    let b_id = b.runtime.endpoint().id();

    // A creates the room and subscribes to it, seeding B as its neighbour.
    let (topic, ticket) = create_room(&a.runtime).await.expect("room created");
    a.runtime
        .join_room_with_peers(*topic.as_bytes(), vec![b_id])
        .await
        .expect("creating runtime subscribes to its own room");
    assert_eq!(
        a.runtime.storage().room_memberships().expect("memberships"),
        vec![topic],
        "create_room persists the creator's membership"
    );

    // B joins by ticket.
    let joined = join_by_ticket(&b.runtime, &ticket, vec![a_id])
        .await
        .expect("ticket joins the room");
    assert_eq!(joined.topic, topic);
    assert_eq!(
        b.runtime.storage().room_memberships().expect("memberships"),
        vec![topic],
        "join_by_ticket persists the joining membership"
    );
    // The same production snapshot projection consumed by the desktop room
    // list must reflect invite acceptance immediately, for both peers.
    for (label, runtime) in [("A", &a.runtime), ("B", &b.runtime)] {
        assert!(
            runtime
                .get_app_snapshot()
                .rooms
                .iter()
                .any(|room| room.id == topic.to_string()),
            "{label}'s room list contains the accepted room"
        );
    }

    // Deliver one message so the join is proven at the transport level, not
    // just in the membership table.
    broadcast_until_persisted(
        &a.runtime,
        &key_a,
        &topic,
        "before restart",
        &b.runtime,
        1,
        8,
    )
    .await;

    // ── Restart B on the same data directory ────────────────────────────
    let mut b = b;
    let session_b = b.runtime.room_sender_session();
    session_b.leave(topic).await;
    b.runtime.stop().await.expect("runtime B stops");

    let (ep_b2, _) = bind_peer(relay_map.clone(), &memory).await;
    let mut b2 = start_peer(dir_b.path(), ep_b2, key_b.clone()).await;
    memory.add_endpoint_info(
        b2.runtime
            .endpoint()
            .addr()
            .with_relay_url(relay_url.clone()),
    );

    assert_eq!(
        b2.runtime
            .storage()
            .room_memberships()
            .expect("memberships"),
        vec![topic],
        "the membership row survives a restart on the same data directory"
    );

    let rejoined = join_by_ticket(&b2.runtime, &ticket, vec![a_id])
        .await
        .expect("the room is still joinable after a restart");
    assert_eq!(rejoined.topic, topic, "re-joining resolves the same room");

    // Membership is idempotent, not duplicated, across the restart.
    assert_eq!(
        b2.runtime
            .storage()
            .room_memberships()
            .expect("memberships"),
        vec![topic]
    );

    b2.runtime.stop().await.expect("runtime B' stops");
    a.runtime.stop().await.expect("runtime A stops");
}

/// Proof 2 — leave really unsubscribes, drops the row, and re-join works.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn leave_room_drops_subscription_and_membership_and_rejoin_works() {
    let (relay_map, relay_url, _relay_guard) = iroh::test_utils::run_relay_server()
        .await
        .expect("in-process relay starts");
    let memory = MemoryLookup::new();
    let (ep_a, key_a) = bind_peer(relay_map.clone(), &memory).await;
    let (ep_b, key_b) = bind_peer(relay_map.clone(), &memory).await;

    let dir_a = tempfile::tempdir().expect("temp data dir A");
    let dir_b = tempfile::tempdir().expect("temp data dir B");
    let mut a = start_peer(dir_a.path(), ep_a, key_a.clone()).await;
    let mut b = start_peer(dir_b.path(), ep_b, key_b.clone()).await;

    memory.add_endpoint_info(
        a.runtime
            .endpoint()
            .addr()
            .with_relay_url(relay_url.clone()),
    );
    memory.add_endpoint_info(
        b.runtime
            .endpoint()
            .addr()
            .with_relay_url(relay_url.clone()),
    );
    let a_id = a.runtime.endpoint().id();
    let b_id = b.runtime.endpoint().id();

    let (topic, ticket) = create_room(&a.runtime).await.expect("room created");
    a.runtime
        .join_room_with_peers(*topic.as_bytes(), vec![b_id])
        .await
        .expect("creator subscribes");
    join_by_ticket(&b.runtime, &ticket, vec![a_id])
        .await
        .expect("joiner subscribes");

    // Baseline: delivery works while joined.
    broadcast_until_persisted(&a.runtime, &key_a, &topic, "while joined", &b.runtime, 1, 8).await;

    // ── Leave ───────────────────────────────────────────────────────────
    leave_room(&b.runtime, topic).await.expect("leave succeeds");
    assert!(
        b.runtime
            .storage()
            .room_memberships()
            .expect("memberships")
            .is_empty(),
        "leave_room deletes the persisted membership row"
    );
    assert!(
        !b.runtime
            .get_app_snapshot()
            .rooms
            .iter()
            .any(|room| room.id == topic.to_string()),
        "B's room list removes the room after leaving"
    );
    assert!(
        a.runtime
            .get_app_snapshot()
            .rooms
            .iter()
            .any(|room| room.id == topic.to_string()),
        "A remains a member after B leaves"
    );

    // No ghost subscriber: a later broadcast must not reach B's store.
    let before = b
        .runtime
        .message_store()
        .count_messages_for_topic(topic.as_bytes())
        .expect("message count");
    for _ in 0..3 {
        a.runtime
            .room_sender_session()
            .broadcast(*topic.as_bytes(), signed_text(&key_a, "after leaving"))
            .await
            .expect("broadcast accepted");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    let after = b
        .runtime
        .message_store()
        .count_messages_for_topic(topic.as_bytes())
        .expect("message count");
    assert_eq!(
        before, after,
        "a runtime that left must not persist broadcasts for the room"
    );

    // ── Re-join ─────────────────────────────────────────────────────────
    join_by_ticket(&b.runtime, &ticket, vec![a_id])
        .await
        .expect("re-join succeeds");
    assert_eq!(
        b.runtime.storage().room_memberships().expect("memberships"),
        vec![topic],
        "re-join restores the membership row"
    );
    broadcast_until_persisted(
        &a.runtime,
        &key_a,
        &topic,
        "after rejoining",
        &b.runtime,
        after + 1,
        8,
    )
    .await;

    b.runtime.stop().await.expect("runtime B stops");
    a.runtime.stop().await.expect("runtime A stops");
}

/// Proof 3 — the directory query reads gold runtime state, not a passed-in
/// snapshot.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn directory_query_reads_the_runtime_owned_live_directory() {
    let memory = MemoryLookup::new();
    let secret_key = SecretKey::generate();
    let endpoint = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Disabled)
        .secret_key(secret_key.clone())
        .bind()
        .await
        .expect("loopback endpoint binds");
    endpoint
        .address_lookup()
        .expect("preset exposes an address lookup")
        .add(memory);

    let dir = tempfile::tempdir().expect("temp data dir");
    let mut runtime = start_peer(dir.path(), endpoint, secret_key).await;

    // A fresh runtime has an empty directory: the query reflects runtime
    // state, so nothing can be injected by handing the query a snapshot.
    assert!(
        directory_query(&runtime.runtime)
            .expect("directory query")
            .is_empty(),
        "the runtime directory starts empty"
    );

    // Publish a real advertisement for the real public lobby topic through the
    // same ingestion seam the discovery lane uses.
    let owner = SecretKey::generate();
    let lobby_topic = public_lobby_topic(PublicNetwork::Test);
    let mut advert = PublicRoomAdvertisement::minimal(
        lobby_topic,
        "Boru Lounge".to_string(),
        *owner.public().as_bytes(),
    );
    advert.approximate_member_count = Some(7);
    advert.last_active_hint_secs = Some(1_700_000_000);
    advert.sign(&owner);

    let publisher = owner.public();
    runtime
        .runtime
        .apply_room_advertisement(
            advert,
            publisher,
            AdvertisementAuth::Verified { publisher },
            1,
            1_700_000_100,
        )
        .expect("advertisement applies to the live directory");

    let entries = directory_query(&runtime.runtime).expect("directory query");
    assert_eq!(entries.len(), 1, "one advertisement yields one entry");
    let entry = &entries[0];
    assert_eq!(
        entry.advert.room_id, lobby_topic,
        "entry is the lobby topic"
    );
    assert_eq!(entry.advert.room_name, "Boru Lounge");
    assert_eq!(
        entry.advert.approximate_member_count,
        Some(7),
        "member count comes from the live advertisement, not a default"
    );
    assert_eq!(
        entry.advert.last_active_hint_secs,
        Some(1_700_000_000),
        "last-activity hint comes from the live advertisement"
    );
    assert!(
        matches!(entry.auth, AdvertisementAuth::Verified { .. }),
        "the stored entry carries its publisher-authentication verdict"
    );
    assert_eq!(entry.publisher, publisher, "publisher is recorded");
    assert!(
        entry.expires_at > entry.last_seen,
        "the entry carries a live TTL, not an epoch default"
    );

    runtime.runtime.stop().await.expect("runtime stops");
}
