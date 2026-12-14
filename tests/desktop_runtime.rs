#![cfg(feature = "net")]

#[tokio::test]
async fn runtime_event_burst_replays_and_overflow_requests_resnapshot() {
    let dir = tempfile::tempdir().expect("temporary data directory");
    let runtime = boru_core::desktop_runtime::DesktopRuntime::start(dir.path())
        .await
        .expect("headless runtime starts");
    let mut live = runtime.subscribe_sequenced_ui_events();
    let cursor = runtime.event_cursor();

    // Deliberately exceed the live broadcast capacity. Journal replay is the
    // deterministic recovery path when a receiver reports Lagged.
    for _ in 0..400 {
        runtime
            .publish_ui_event(boru_core::ui_events::UiEvent::FriendsListChanged)
            .expect("legacy event receiver is subscribed by runtime");
    }
    assert!(matches!(
        live.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_))
    ));
    match runtime.replay_ui_events_from(&cursor) {
        boru_core::ui_events::ReplayResult::Events(events) => {
            assert_eq!(events.len(), 400);
            assert!(events
                .iter()
                .enumerate()
                .all(|(index, event)| { event.revision == cursor.revision + index as u64 + 1 }));
        }
        boru_core::ui_events::ReplayResult::Resnapshot { .. } => {
            panic!("burst is within the journal retention window")
        }
    }

    for _ in 0..4097 {
        runtime
            .publish_ui_event(boru_core::ui_events::UiEvent::FriendsListChanged)
            .expect("legacy event receiver is subscribed by runtime");
    }
    assert!(matches!(
        runtime.replay_ui_events_from(&cursor),
        boru_core::ui_events::ReplayResult::Resnapshot { .. }
    ));
    let mut runtime = runtime;
    runtime.stop().await.expect("runtime shuts down");
}

#[tokio::test]
async fn desktop_runtime_starts_and_stops_without_gui() {
    let dir = tempfile::tempdir().expect("temporary data directory");
    let mut runtime = boru_core::desktop_runtime::DesktopRuntime::start(dir.path())
        .await
        .expect("headless runtime starts");

    let duplicate = match boru_core::desktop_runtime::DesktopRuntime::start(dir.path()).await {
        Ok(_) => panic!("a second runtime must not claim the profile"),
        Err(error) => error,
    };
    assert!(duplicate.to_string().contains("profile is already in use"));

    let worker_stopped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker_stopped_clone = worker_stopped.clone();
    runtime.spawn_worker(move |cancel| async move {
        cancel.cancelled().await;
        worker_stopped_clone.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    let _endpoint_addr = runtime.endpoint().addr();

    runtime.stop().await.expect("runtime shuts down cleanly");
    assert!(worker_stopped.load(std::sync::atomic::Ordering::SeqCst));
    runtime.stop().await.expect("shutdown is idempotent");

    // The profile lock is held throughout the runtime and released on stop.
    let restarted = boru_core::desktop_runtime::DesktopRuntime::start(dir.path())
        .await
        .expect("runtime restarts after shutdown");
    let mut restarted = restarted;
    restarted
        .stop()
        .await
        .expect("restarted runtime shuts down");
}

#[test]
fn tauri_profile_uses_one_runtime_startup_and_one_window() {
    let tauri_source = include_str!("../desktop/src-tauri/src/lib.rs");
    let tauri_config = include_str!("../desktop/src-tauri/tauri.conf.json");

    assert_eq!(
        tauri_source
            .matches("DesktopRuntime::start_from_config(")
            .count(),
        1
    );
    assert!(tauri_source.contains("RunEvent::Exit"));
    assert!(tauri_source.contains("runtime.stop()"));
    let config: serde_json::Value = serde_json::from_str(tauri_config).expect("valid Tauri config");
    assert_eq!(config["app"]["windows"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn queued_outbox_survives_runtime_shutdown_and_restart() {
    let dir = tempfile::tempdir().expect("temporary data directory");
    let topic = boru_core::proto::TopicId::from_bytes([0x42; 32]);
    let payload = b"encrypted pending payload";

    let mut runtime = boru_core::desktop_runtime::DesktopRuntime::start(dir.path())
        .await
        .expect("headless runtime starts");
    let storage = boru_core::storage::Storage::open(dir.path()).expect("storage opens");
    storage
        .insert_outgoing_message(41, &topic, "test-hash", payload)
        .expect("pending outbox entry is persisted");
    runtime.stop().await.expect("explicit shutdown completes");
    drop(storage);

    let mut restarted = boru_core::desktop_runtime::DesktopRuntime::start(dir.path())
        .await
        .expect("profile lock was released and runtime restarted");
    let storage = boru_core::storage::Storage::open(dir.path()).expect("storage reopens");
    let pending = storage
        .list_pending_outgoing()
        .expect("pending outbox can be read after restart");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].event_id, 41);
    assert_eq!(pending[0].topic, topic);
    assert_eq!(pending[0].signed_bytes, payload);
    assert_eq!(pending[0].delivery_state, "queued");
    restarted.stop().await.expect("restarted runtime stops");
}

#[tokio::test]
async fn config_runtime_connects_forwards_remote_whisper_event_and_stops() {
    let dir = tempfile::tempdir().expect("temporary data directory");
    let config = boru_core::desktop_runtime::DesktopRuntimeConfig {
        data_dir: dir.path().to_path_buf(),
        secret_key: None,
        relay_mode: iroh::RelayMode::Disabled,
        bind_port: 0,
        enable_mdns: false,
        enable_dht: false,
        publish_direct_addresses: false,
    };
    let (mut runtime, _handles) =
        boru_core::desktop_runtime::DesktopRuntime::start_from_config(config)
            .await
            .expect("config-based headless runtime starts");
    let addr = runtime.endpoint().addr();
    assert!(!addr.id.to_string().is_empty());

    let client_key = iroh::SecretKey::generate();
    let client = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(client_key.clone())
        .relay_mode(iroh::RelayMode::Disabled)
        .bind()
        .await
        .expect("loopback client endpoint binds");
    let (client_whisper, _client_events) =
        boru_core::whisper::WhisperBuilder::new(client.clone(), client_key).spawn();
    let mut ui_events = runtime.subscribe_ui_events();
    client_whisper
        .connect_to(addr.id, addr)
        .await
        .expect("client connects to runtime whisper protocol");
    client_whisper
        .send_dm(
            runtime.endpoint().secret_key().public(),
            "headless integration".into(),
        )
        .await
        .expect("remote DM is sent");

    let event = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            match ui_events.recv().await {
                Ok(
                    event @ boru_core::ui_events::UiEvent::ProtocolEvent {
                        source: "whisper", ..
                    },
                ) => break event,
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(error) => panic!("runtime UI event channel closed: {error}"),
            }
        }
    })
    .await
    .expect("remote whisper protocol event reaches headless subscriber");
    assert!(matches!(
        event,
        boru_core::ui_events::UiEvent::ProtocolEvent {
            source: "whisper",
            ..
        }
    ));

    runtime.stop().await.expect("runtime shuts down cleanly");
    runtime
        .stop()
        .await
        .expect("runtime shutdown is idempotent");
    client.close().await;
}

#[tokio::test]
async fn production_handler_graph_starts_and_stops_headlessly() {
    let dir = tempfile::tempdir().expect("temporary data directory");
    let secret_key = iroh::SecretKey::generate();
    let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(secret_key.clone())
        .relay_mode(iroh::RelayMode::Disabled)
        .bind()
        .await
        .expect("loopback endpoint binds");
    let parts = boru_core::desktop_runtime::DesktopRuntimeParts {
        endpoint,
        secret_key,
        storage: std::sync::Arc::new(
            boru_core::storage::Storage::open(dir.path()).expect("storage opens"),
        ),
        data_dir: dir.path().to_path_buf(),
        friends: boru_core::friends::FriendsStore::empty_at(dir.path()),
        file_offer_registry: std::sync::Arc::new(std::sync::Mutex::new(
            boru_core::file_offer::FileOfferRegistry::new(),
        )),
        transfer_store: std::sync::Arc::new(
            boru_core::transfer_state_projection::TransferStateStore::new(16),
        ),
        outbound_item_labels: std::sync::Arc::new(std::sync::Mutex::new(
            std::collections::HashMap::new(),
        )),
    };
    let (mut runtime, handles) = boru_core::desktop_runtime::DesktopRuntime::start_with(parts)
        .await
        .expect("production handler graph starts");
    let addr = runtime.endpoint().addr();
    assert!(!addr.id.to_string().is_empty());

    // Exercise every production ALPN registered by start_with. A successful
    // connect means the remote router negotiated and accepted that protocol.
    let alpns: &[&[u8]] = &[
        boru_core::net::GOSSIP_ALPN,
        iroh_blobs::ALPN,
        boru_core::chat_core::friend_ping::FRIEND_PING_ALPN,
        boru_core::backfill::BACKFILL_ALPN,
        boru_core::whisper::WHISPER_ALPN,
        boru_core::inbox::INBOX_ALPN,
        boru_core::protocol_version::CATALOGUE_ALPN,
        boru_core::net::FILE_ACCESS_ALPN,
        boru_core::file_offer_protocol::FILE_OFFER_ALPN,
        boru_core::tunnel::BORU_TUNNEL_ALPN,
        boru_core::call::manager::CALL_ALPN,
        boru_core::companion_protocol::COMPANION_ALPN,
    ];
    let client = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .relay_mode(iroh::RelayMode::Disabled)
        .bind()
        .await
        .expect("loopback client endpoint binds");
    for alpn in alpns {
        let connection = client
            .connect(addr.clone(), alpn)
            .await
            .unwrap_or_else(|error| panic!("production ALPN {:?} was not accepted: {error}", alpn));
        connection.close(0u32.into(), b"test complete");
    }

    // BRT-008b: the blob provider stream is now consumed by a runtime-owned
    // worker that projects served transfers into `TransferStateStore` and the
    // durable `transfer_activity` table. The former debug-only pump — which
    // echoed a `blob` ProtocolEvent onto the UI broadcast — is gone, so a bare
    // connection must NOT produce a UI event. Ownership is asserted by the
    // worker count below; a connection alone performs no blob GET, so the
    // projection stays empty.
    assert!(
        handles.transfer_store.snapshot().is_empty(),
        "a connection with no blob GET must not project a transfer"
    );

    drop(handles);
    assert!(
        runtime.active_worker_count() >= 5,
        "protocol event pumps are runtime-owned workers"
    );
    runtime.stop().await.expect("production runtime stops");
    assert_eq!(
        runtime.active_worker_count(),
        0,
        "shutdown joins every runtime worker"
    );
    runtime
        .stop()
        .await
        .expect("production runtime stop is idempotent");
    assert_eq!(
        runtime.active_worker_count(),
        0,
        "repeated shutdown leaves no workers"
    );
}

/// Source-level audit of the headless handler graph (BRT-008b).
///
/// The runtime module must own every production ALPN registration without
/// depending on Iced, and must keep the exact residual anchors documented in
/// `docs/brt-008b-handler-inventory.md`.
#[test]
fn desktop_runtime_owns_full_alpn_graph_without_gui() {
    let source = include_str!("../src/desktop_runtime.rs");

    assert!(
        !source.contains("iced::"),
        "headless runtime must not depend on Iced"
    );

    let graph = source
        .split_once("let router_builder = iroh::protocol::Router::builder")
        .and_then(|(_, rest)| rest.split_once("let router = router_builder.spawn();"))
        .map(|(graph, _)| graph)
        .expect("runtime builds the production router graph");
    assert_eq!(
        graph.matches(".accept(").count(),
        13,
        "runtime must register all 13 production ALPNs"
    );
    for alpn in [
        "GOSSIP_ALPN",
        "iroh_blobs::ALPN",
        "FRIEND_PING_ALPN",
        "BACKFILL_ALPN",
        "WHISPER_ALPN",
        "INBOX_ALPN",
        "CATALOGUE_ALPN",
        "FILE_ACCESS_ALPN",
        "FILE_OFFER_ALPN",
        "BORU_TUNNEL_ALPN",
        "CALL_ALPN",
        "COMPANION_ALPN",
        "SCREEN_SHARE_ALPN",
    ] {
        assert!(graph.contains(alpn), "runtime must register {alpn}");
        assert!(
            graph.contains("#[cfg(feature = \"screen-sharing\")]") || alpn != "SCREEN_SHARE_ALPN",
            "screen-share registration must stay feature-gated"
        );
    }

    // Two of the four original residuals are delivered by runtime construction;
    // the remaining two stay explicit anchors until their seams are moved.
    for anchor in ["1833-1848"] {
        assert!(
            source.contains(&format!("RESIDUAL BRT-008b: src/bin/boru/main.rs:{anchor}")),
            "missing residual anchor main.rs:{anchor}"
        );
    }
    for delivered in [
        "pub async fn install_inbox_replay_callbacks(",
        "pub(crate) async fn consume_outbound_provider_events(",
    ] {
        assert!(
            source.contains(delivered),
            "runtime must own the delivered BRT-008b seam: {delivered}"
        );
    }
    for anchor in ["1228-1277", "1135-1142"] {
        assert!(
            !source.contains(&format!("RESIDUAL BRT-008b: src/bin/boru/main.rs:{anchor}")),
            "main.rs:{anchor} is runtime-owned now and must not be listed as residual"
        );
    }
    assert!(
        source.contains("runtime.spawn_worker(move |cancel|")
            && source.contains("consume_outbound_provider_events("),
        "the provider consumer must be a runtime-owned, cancellation-aware worker"
    );
}

/// The whisper pump must project an authenticated control exactly once and must
/// reject a control whose signer is not the peer that transported it.
///
/// This drives the real receiver: a loopback whisper client sends signed
/// controls through the production `start_from_config` graph, so the assertion
/// covers signature verification, transport/signer binding, and duplicate
/// suppression in the runtime-owned pump rather than a helper in isolation.
#[tokio::test]
async fn whisper_pump_projects_authenticated_control_once_and_rejects_mismatch() {
    use boru_core::contact::{ContactAction, SignedContactMessage};
    use boru_core::ui_events::UiEvent;
    use std::time::Duration;

    let dir = tempfile::tempdir().expect("temporary data directory");
    let config = boru_core::desktop_runtime::DesktopRuntimeConfig {
        data_dir: dir.path().to_path_buf(),
        secret_key: None,
        relay_mode: iroh::RelayMode::Disabled,
        bind_port: 0,
        enable_mdns: false,
        enable_dht: false,
        publish_direct_addresses: false,
    };
    let (mut runtime, _handles) =
        boru_core::desktop_runtime::DesktopRuntime::start_from_config(config)
            .await
            .expect("config-based runtime starts");
    let addr = runtime.endpoint().addr();
    let local_id = runtime.endpoint().secret_key().public();

    let client_key = iroh::SecretKey::generate();
    let client = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(client_key.clone())
        .relay_mode(iroh::RelayMode::Disabled)
        .bind()
        .await
        .expect("loopback client endpoint binds");
    let (client_whisper, _client_events) =
        boru_core::whisper::WhisperBuilder::new(client.clone(), client_key.clone()).spawn();
    let mut events = runtime.subscribe_ui_events();
    client_whisper
        .connect_to(addr.id, addr)
        .await
        .expect("client connects to the runtime whisper protocol");

    /// Drain the UI broadcast for `window`, panicking if a typed control
    /// projection appears.
    async fn assert_no_control(
        events: &mut tokio::sync::broadcast::Receiver<UiEvent>,
        window: Duration,
        context: &str,
    ) {
        let idle = tokio::time::sleep(window);
        tokio::pin!(idle);
        loop {
            tokio::select! {
                _ = &mut idle => return,
                received = events.recv() => match received {
                    Ok(UiEvent::ContactControl { from, action }) => {
                        panic!("{context}: unexpected projection from {from} of {action:?}")
                    }
                    Ok(_) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(error) => panic!("{context}: runtime UI event channel closed: {error}"),
                },
            }
        }
    }

    // A control signed by a key that is not the transporting peer must be
    // dropped before projection.
    let forged_key = iroh::SecretKey::generate();
    let accept = ContactAction::FriendRequestAccepted;
    let forged = SignedContactMessage::sign(&forged_key, &accept).expect("forged control signs");
    client_whisper
        .send_control(local_id, bytes::Bytes::from(forged))
        .await
        .expect("forged control is transported");
    assert_no_control(
        &mut events,
        Duration::from_millis(1200),
        "signer/transport mismatch must not project",
    )
    .await;

    // The same action signed by the real transport peer projects once.
    let signed = bytes::Bytes::from(
        SignedContactMessage::sign(&client_key, &accept).expect("control signs and encodes"),
    );
    client_whisper
        .send_control(local_id, signed.clone())
        .await
        .expect("authenticated control is transported");
    let projection = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match events.recv().await {
                Ok(event @ UiEvent::ContactControl { .. }) => break event,
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(error) => panic!("runtime UI event channel closed: {error}"),
            }
        }
    })
    .await
    .expect("authenticated control reaches the headless subscriber");
    match projection {
        UiEvent::ContactControl { from, action } => {
            assert_eq!(from, client_key.public(), "projected signer is the transport peer");
            assert_eq!(action, accept);
        }
        other => panic!("expected typed contact projection, got {other:?}"),
    }

    // A byte-identical replay must not project a second time.
    client_whisper
        .send_control(local_id, signed)
        .await
        .expect("replayed control is transported");
    assert_no_control(
        &mut events,
        Duration::from_millis(1200),
        "duplicate control must not project",
    )
    .await;

    runtime.stop().await.expect("runtime shuts down cleanly");
    client.close().await;
}
