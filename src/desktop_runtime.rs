//! GUI-independent owner for Boru's transport, persistence, and core event pump.
//!
//! The desktop frontend may consume the returned handles, but this module has no
//! dependency on any GUI toolkit.

use std::{
    fs::File,
    path::{Path, PathBuf},
    str::FromStr,
};

use anyhow::{Context, Result};
use fs2::FileExt;
use iroh::{
    address_lookup::{AddrFilter, DnsAddressLookup, PkarrResolver},
    endpoint::presets,
    Endpoint, RelayMode,
};
use iroh_mainline_address_lookup::DhtAddressLookup;
use iroh_mdns_address_lookup::MdnsAddressLookup;
use tokio::sync::broadcast;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::{
    application_commands::ApplicationCommands,
    application_service::ConversationApplicationService,
    net::{Gossip, GOSSIP_ALPN},
    storage::Storage,
    ui_events::UiEvent,
};

/// Production startup settings for a desktop runtime.
#[derive(Clone, Debug)]
#[allow(missing_docs)]
pub struct DesktopRuntimeConfig {
    pub data_dir: PathBuf,
    pub secret_key: Option<iroh::SecretKey>,
    pub relay_mode: RelayMode,
    pub bind_port: u16,
    pub enable_mdns: bool,
    pub enable_dht: bool,
    pub publish_direct_addresses: bool,
}

/// Headless-capable core transport and persistence runtime.
#[allow(missing_debug_implementations)]
pub struct DesktopRuntime {
    endpoint: Option<Endpoint>,
    router: Option<iroh::protocol::Router>,
    gossip: Gossip,
    message_store: crate::store::MessageStore,
    secret_key: iroh::SecretKey,
    room_senders: std::sync::Arc<
        tokio::sync::Mutex<std::collections::HashMap<crate::TopicId, crate::api::GossipSender>>,
    >,
    #[cfg(any(test, feature = "test-seam", feature = "gui"))]
    broadcast_recorder: std::sync::Arc<std::sync::Mutex<Vec<(crate::TopicId, Vec<u8>)>>>,
    #[cfg(any(test, feature = "test-seam", feature = "gui"))]
    test_bootstrap_peers: std::sync::Arc<std::sync::Mutex<Vec<iroh::EndpointId>>>,
    room_pumps: std::sync::Arc<
        tokio::sync::Mutex<std::collections::HashMap<crate::TopicId, tokio::task::JoinHandle<()>>>,
    >,
    room_members: std::sync::Arc<
        std::sync::Mutex<
            std::collections::HashMap<crate::TopicId, std::collections::HashSet<iroh::EndpointId>>,
        >,
    >,
    storage: std::sync::Arc<Storage>,
    data_dir: PathBuf,
    transfer_store: std::sync::Arc<crate::transfer_state_projection::TransferStateStore>,
    ui_event_tx: broadcast::Sender<UiEvent>,
    ui_events: broadcast::Receiver<UiEvent>,
    event_journal: crate::ui_events::UiEventJournal,
    sequenced_event_tx: broadcast::Sender<crate::ui_events::SequencedUiEvent>,
    profile_lock: Option<ProfileLock>,
    cancellation: CancellationToken,
    workers: JoinSet<()>,
    stopped: bool,
}

/// Inputs required to build the production protocol graph around the caller's endpoint.
#[allow(missing_debug_implementations, missing_docs)]
pub struct DesktopRuntimeParts {
    pub endpoint: Endpoint,
    pub secret_key: iroh::SecretKey,
    pub storage: std::sync::Arc<Storage>,
    pub data_dir: std::path::PathBuf,
    pub friends: crate::friends::FriendsStore,
    pub file_offer_registry: std::sync::Arc<std::sync::Mutex<crate::file_offer::FileOfferRegistry>>,
    pub transfer_store: std::sync::Arc<crate::transfer_state_projection::TransferStateStore>,
    pub outbound_item_labels:
        std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
}

/// Constructed protocol handles and their event streams; no GUI types are exposed.
#[allow(missing_debug_implementations)]
#[allow(missing_docs)]
pub struct DesktopRuntimeHandles {
    pub blobs: iroh_blobs::store::fs::FsStore,
    pub file_offer_registry: std::sync::Arc<std::sync::Mutex<crate::file_offer::FileOfferRegistry>>,
    pub transfer_store: std::sync::Arc<crate::transfer_state_projection::TransferStateStore>,
    pub outbound_item_labels:
        std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
    pub friend_mgr: crate::chat_core::friend_ping::FriendPingManager,
    pub friend_events_rx: std::sync::Arc<
        tokio::sync::Mutex<tokio::sync::mpsc::Receiver<crate::chat_core::friend_ping::FriendEvent>>,
    >,
    pub backfill_handle: crate::backfill::BackfillHandle,
    pub whisper_handle: crate::whisper::WhisperHandle,
    pub whisper_events_rx: std::sync::Arc<
        tokio::sync::Mutex<tokio::sync::mpsc::Receiver<crate::whisper::WhisperEvent>>,
    >,
    pub inbox_handle: crate::inbox::InboxHandle,
    pub inbox_events_rx:
        std::sync::Arc<tokio::sync::Mutex<tokio::sync::mpsc::Receiver<crate::inbox::InboxEvent>>>,
    pub tunnel_service: std::sync::Arc<crate::tunnel::service::TunnelService>,
    pub call_handle: crate::call::manager::CallHandle,
    pub call_events_rx: std::sync::Arc<
        tokio::sync::Mutex<tokio::sync::mpsc::Receiver<crate::call::manager::CallEvent>>,
    >,
    /// Screen-share protocol registered by this runtime (`screen-sharing` only).
    #[cfg(feature = "screen-sharing")]
    pub screen_share: crate::screen_share::protocol::ScreenShareProtocol,
    #[cfg(feature = "screen-sharing")]
    pub screen_share_events:
        tokio::sync::mpsc::Receiver<crate::screen_share::session::SessionEvent>,
    #[cfg(feature = "screen-sharing")]
    pub screen_share_media:
        tokio::sync::mpsc::Receiver<crate::screen_share::protocol::InboundMedia>,
    #[cfg(feature = "screen-sharing")]
    pub screen_share_audio:
        tokio::sync::mpsc::Receiver<crate::screen_share::protocol::InboundAudio>,
    #[cfg(feature = "screen-sharing")]
    pub screen_share_events_tx:
        tokio::sync::mpsc::Sender<crate::screen_share::session::SessionEvent>,
}

/// Advisory process-wide lock for one on-disk Boru profile.
struct ProfileLock {
    _file: File,
}

impl ProfileLock {
    fn acquire(data_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(data_dir)
            .with_context(|| format!("create profile directory {}", data_dir.display()))?;
        let path = data_dir.join(".boru-profile.lock");
        let file = File::options()
            .create(true)
            .read(true)
            .write(true)
            .open(&path)
            .with_context(|| format!("open profile lock {}", path.display()))?;
        file.try_lock_exclusive()
            .with_context(|| format!("profile is already in use: {}", data_dir.display()))?;
        Ok(Self { _file: file })
    }
}

impl Drop for ProfileLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self._file);
    }
}

/// Owned handle to a runtime's room subscriptions.
///
/// Cloned out of [`DesktopRuntime`] so asynchronous room work can run without
/// holding the runtime mutex: a `std` guard held across `.await` makes command
/// futures non-`Send`. The sender map and gossip client are both shared
/// handles, so a session observes the same subscriptions as its runtime.
#[derive(Debug, Clone)]
pub struct RoomSenderSession {
    gossip: Gossip,
    senders: std::sync::Arc<
        tokio::sync::Mutex<std::collections::HashMap<crate::TopicId, crate::api::GossipSender>>,
    >,
    #[cfg(any(test, feature = "test-seam", feature = "gui"))]
    broadcast_recorder: std::sync::Arc<std::sync::Mutex<Vec<(crate::TopicId, Vec<u8>)>>>,
    pumps: std::sync::Arc<
        tokio::sync::Mutex<std::collections::HashMap<crate::TopicId, tokio::task::JoinHandle<()>>>,
    >,
    members: std::sync::Arc<
        std::sync::Mutex<
            std::collections::HashMap<crate::TopicId, std::collections::HashSet<iroh::EndpointId>>,
        >,
    >,
    message_store: crate::store::MessageStore,
    local_user_id: [u8; 32],
    cancellation: CancellationToken,
    publisher: RoomEventPublisher,
    #[cfg(any(test, feature = "test-seam", feature = "gui"))]
    test_bootstrap_peers: std::sync::Arc<std::sync::Mutex<Vec<iroh::EndpointId>>>,
}

/// Publishes core UI events from room pumps without holding the runtime mutex.
///
/// Mirrors [`DesktopRuntime::publish_ui_event`]: every event is appended to the
/// journal (so snapshot/replay cursors stay exact), sequenced, then broadcast.
#[derive(Debug, Clone)]
struct RoomEventPublisher {
    tx: broadcast::Sender<UiEvent>,
    journal: crate::ui_events::UiEventJournal,
    sequenced_tx: broadcast::Sender<crate::ui_events::SequencedUiEvent>,
}

impl RoomEventPublisher {
    fn publish(&self, event: UiEvent) {
        let item = self.journal.append(event.clone());
        let _ = self.sequenced_tx.send(item);
        let _ = self.tx.send(event);
    }
}

impl RoomSenderSession {
    /// Subscribe to a room once, retain the sender, and keep the receiver in a pump.
    pub async fn join(&self, conversation_id: [u8; 32]) -> Result<()> {
        let topic = crate::TopicId::from_bytes(conversation_id);
        if self.senders.lock().await.contains_key(&topic) {
            return Ok(());
        }
        #[cfg(any(test, feature = "test-seam", feature = "gui"))]
        let peers = self.test_bootstrap_peers.lock().unwrap().clone();
        #[cfg(not(any(test, feature = "test-seam", feature = "gui")))]
        let peers = Vec::new();
        let (sender, receiver) = self.gossip.subscribe(topic, peers).await?.split();
        self.senders.lock().await.entry(topic).or_insert(sender);
        // The receiver must outlive this call: dropping it stops room traffic.
        // One pump per topic, spawned with a child token so runtime shutdown
        // cancels it and `DesktopRuntime::stop` joins the recorded handle.
        let mut pumps = self.pumps.lock().await;
        if !pumps.contains_key(&topic) {
            let handle = tokio::spawn(pump_room_events(
                receiver,
                conversation_id,
                self.message_store.clone(),
                self.local_user_id,
                self.publisher.clone(),
                topic,
                self.members.clone(),
                self.cancellation.child_token(),
            ));
            pumps.insert(topic, handle);
        }
        Ok(())
    }

    /// Set gossip bootstrap peers for deterministic runtime integration fixtures.
    #[cfg(any(test, feature = "test-seam", feature = "gui"))]
    pub fn set_bootstrap_peers_for_test(&self, peers: Vec<iroh::EndpointId>) {
        *self.test_bootstrap_peers.lock().unwrap() = peers;
    }

    /// Whether the subscribed room currently has at least one remote neighbor.
    fn has_neighbors(&self, topic: &crate::TopicId) -> bool {
        self.members
            .lock()
            .unwrap()
            .get(topic)
            .is_some_and(|members| !members.is_empty())
    }

    /// Broadcast encoded protocol bytes to a room, joining it when needed.
    pub async fn broadcast(&self, conversation_id: [u8; 32], encoded: Vec<u8>) -> Result<()> {
        self.join(conversation_id).await?;
        let topic = crate::TopicId::from_bytes(conversation_id);
        let sender = {
            let senders = self.senders.lock().await;
            senders.get(&topic).cloned()
        };
        let Some(sender) = sender else {
            return Err(n0_error::anyerr!("room sender missing after join").into());
        };
        #[cfg(any(test, feature = "test-seam", feature = "gui"))]
        self.broadcast_recorder
            .lock()
            .expect("broadcast recorder poisoned")
            .push((topic, encoded.clone()));
        sender.broadcast(bytes::Bytes::from(encoded)).await?;
        Ok(())
    }

    /// Clone the shared test recorder containing topic IDs and encoded payloads.
    #[cfg(any(test, feature = "test-seam", feature = "gui"))]
    pub fn recorded_broadcasts(
        &self,
    ) -> std::sync::Arc<std::sync::Mutex<Vec<(crate::TopicId, Vec<u8>)>>> {
        self.broadcast_recorder.clone()
    }

    /// Remove all captured broadcasts from the shared test recorder.
    #[cfg(any(test, feature = "test-seam", feature = "gui"))]
    pub fn clear_recorded_broadcasts(&self) {
        self.broadcast_recorder
            .lock()
            .expect("broadcast recorder poisoned")
            .clear();
    }

    /// Feed one room frame through the exact path the room pump uses.
    ///
    /// The pump itself needs a live `GossipReceiver`, so tests that assert
    /// exactly-once persistence and event publication drive this instead of
    /// standing up two gossip nodes.
    #[cfg(any(test, feature = "test-seam", feature = "gui"))]
    pub fn ingest_room_frame_for_test(
        &self,
        conversation_id: [u8; 32],
        content: &[u8],
    ) -> Result<bool> {
        ingest_room_frame(
            content,
            conversation_id,
            &self.message_store,
            self.local_user_id,
            &self.publisher,
        )
    }
}

/// Room-doc markers: metadata (`0xFE`) and roster (`0xFF`) frames are not
/// `SignedMessage`s and must never reach the decoder.
const METADATA_MARKER: u8 = 0xFE;
const ROSTER_MARKER: u8 = 0xFF;

/// Map a decoded protocol message onto a persistable chat row.
///
/// Only text-shaped variants persist here. Every other variant is a protocol
/// signal (presence, receipts, reactions, shares) owned by another subsystem, so
/// it is skipped rather than coerced into a text body.
fn persistable_text(message: &crate::chat_core::Message) -> Option<&str> {
    match message {
        crate::chat_core::Message::Message { text } => Some(text.as_str()),
        crate::chat_core::Message::ThreadMessage { text, .. } => Some(text.as_str()),
        // TODO(desktop-pump): non-text variants are persisted by their owning
        // subsystem; no generic text mapping is invented here.
        _ => None,
    }
}

fn update_room_members(
    members: &std::sync::Mutex<
        std::collections::HashMap<crate::TopicId, std::collections::HashSet<iroh::EndpointId>>,
    >,
    topic: crate::TopicId,
    event: &crate::api::Event,
) {
    let mut members = members.lock().unwrap();
    match event {
        crate::api::Event::NeighborUp(peer) => {
            members.entry(topic).or_default().insert(*peer);
        }
        crate::api::Event::NeighborDown(peer) => {
            if let Some(peers) = members.get_mut(&topic) {
                peers.remove(peer);
            }
        }
        _ => {}
    }
}

/// Persist one room's traffic and publish exactly-once UI events.
async fn pump_room_events(
    mut receiver: crate::api::GossipReceiver,
    conversation_id: [u8; 32],
    message_store: crate::store::MessageStore,
    local_user_id: [u8; 32],
    publisher: RoomEventPublisher,
    topic: crate::TopicId,
    members: std::sync::Arc<
        std::sync::Mutex<
            std::collections::HashMap<crate::TopicId, std::collections::HashSet<iroh::EndpointId>>,
        >,
    >,
    cancel: CancellationToken,
) {
    use n0_future::StreamExt as _;
    loop {
        let next = tokio::select! {
            _ = cancel.cancelled() => break,
            next = receiver.next() => next,
        };
        let Some(Ok(event)) = next else { break };
        if matches!(
            event,
            crate::api::Event::NeighborUp(_) | crate::api::Event::NeighborDown(_)
        ) {
            update_room_members(&members, topic, &event);
            continue;
        }
        let message = match event {
            crate::api::Event::Received(message) => message,
            crate::api::Event::NeighborUp(_)
            | crate::api::Event::NeighborDown(_)
            | crate::api::Event::Lagged
            | crate::api::Event::MissingMessages { .. } => continue,
        };
        let _ = ingest_room_frame(
            message.content.as_ref(),
            conversation_id,
            &message_store,
            local_user_id,
            &publisher,
        );
    }
    members.lock().unwrap().remove(&topic);
}

/// Persist one room frame and publish its exactly-once UI events.
///
/// This is the pump body minus the transport: `Ok(true)` means the frame became
/// a new row (and its two events were published), `Ok(false)` means the frame was
/// a room-doc marker, an undecodable payload, a non-text variant, or a duplicate
/// that `insert_chat_message` rejected. Errors are the store's; the pump ignores
/// them so one bad frame cannot kill a room's subscription.
fn ingest_room_frame(
    content: &[u8],
    conversation_id: [u8; 32],
    message_store: &crate::store::MessageStore,
    local_user_id: [u8; 32],
    publisher: &RoomEventPublisher,
) -> Result<bool> {
    if matches!(
        content.first(),
        Some(&METADATA_MARKER) | Some(&ROSTER_MARKER)
    ) {
        return Ok(false);
    }
    let Ok((from, decoded, sent_at)) = crate::chat_core::SignedMessage::verify_and_decode(content)
    else {
        return Ok(false);
    };
    let msg_hash: [u8; 32] = *blake3::hash(content).as_bytes();
    let receipt_hash = match &decoded {
        crate::chat_core::Message::ReadReceipt { message_hash }
        | crate::chat_core::Message::ReadReceiptExact { message_hash, .. } => Some(*message_hash),
        _ => None,
    };
    if let Some(receipt_hash) = receipt_hash {
        // Resolve the acknowledged content hash to its local SQLite row id
        // before changing state or publishing any UI event.
        let Some(row) = message_store.find_message_by_hash(&receipt_hash)? else {
            tracing::debug!("ignoring read receipt for unknown message hash");
            return Ok(false);
        };
        if message_store.update_message_delivery_state_monotonic(&receipt_hash, "seen")? {
            publisher.publish(UiEvent::DeliveryStateChanged {
                message_id: row.id,
                state: crate::chat_history::DeliveryState::Seen,
            });
        }
        return Ok(false);
    }
    let Some(text) = persistable_text(&decoded) else {
        return Ok(false);
    };
    // `insert_chat_message` owns the row+unread transaction: `Ok(true)` is the
    // exactly-once gate for a genuinely new row, `Ok(false)` a duplicate.
    let unread_before = message_store
        .get_unread_count(&conversation_id)?
        .unwrap_or(0);
    let inserted = message_store.insert_chat_message(
        &msg_hash,
        &conversation_id,
        from.as_bytes(),
        sent_at.saturating_mul(1000),
        "text",
        text,
        Some(content),
        None,
        &local_user_id,
    )?;
    if !inserted {
        return Ok(false);
    }
    if let Some(row) = message_store.find_message_by_hash(&msg_hash)? {
        // Persistence committed before publication, so no subscriber refetch
        // triggered by these events can observe stale state.
        publisher.publish(UiEvent::InboundMessage {
            room_id: data_encoding::HEXLOWER.encode(&conversation_id),
            message_id: row.id,
            sender: *from.as_bytes(),
            timestamp: sent_at.saturating_mul(1000),
            payload: text.to_owned(),
        });
        publisher.publish(UiEvent::MessageInserted { message_id: row.id });
        publisher.publish(UiEvent::ConversationChanged { conversation_id });
        let unread_after = message_store
            .get_unread_count(&conversation_id)?
            .unwrap_or(0);
        if unread_after != unread_before {
            publisher.publish(UiEvent::UnreadChanged {
                room_id: conversation_id,
                unread_count: unread_after,
            });
        }
    }
    Ok(true)
}

impl DesktopRuntime {
    /// Build production-owned identity, endpoint, and stores, then start the runtime.
    pub async fn start_from_config(
        config: DesktopRuntimeConfig,
    ) -> Result<(Self, DesktopRuntimeHandles)> {
        anyhow::ensure!(
            !config.publish_direct_addresses || config.enable_dht,
            "publishing direct addresses requires DHT discovery"
        );
        let data_dir = config.data_dir;
        let profile_lock = ProfileLock::acquire(&data_dir)?;
        let secret_key = match config.secret_key {
            Some(key) => key,
            None => {
                let path = data_dir.join("secret_key.txt");
                if path.exists() {
                    let value = std::fs::read_to_string(&path)
                        .with_context(|| format!("read secret key {}", path.display()))?;
                    iroh::SecretKey::from_str(value.trim()).context("parse profile secret key")?
                } else {
                    let key = iroh::SecretKey::generate();
                    std::fs::write(
                        &path,
                        format!("{}\n", data_encoding::HEXLOWER.encode(&key.to_bytes())),
                    )
                    .with_context(|| format!("write secret key {}", path.display()))?;
                    key
                }
            }
        };
        // mDNS: build the lookup and register its discovery subscriber BEFORE the
        // endpoint binds. The mDNS service caches advertisements but does not
        // replay them to subscribers created later, so subscribing after bind
        // would miss the loopback advertisement (see src/bin/boru/main.rs:1009-1016).
        // This API owns no discovery-event consumer, so the receiver is released
        // once the endpoint is bound; the lookup stays registered with the
        // endpoint's address book and keeps resolving peers.
        let mut endpoint_builder = Endpoint::builder(presets::Minimal);
        let mdns_events = if config.enable_mdns {
            let mdns = MdnsAddressLookup::builder().build(secret_key.public())?;
            let events = mdns.subscribe().await;
            endpoint_builder = endpoint_builder.address_lookup(mdns);
            Some(events)
        } else {
            None
        };
        // This is the sole production Endpoint construction site for this API.
        let endpoint = endpoint_builder
            .secret_key(secret_key.clone())
            // Read-only DNS/pkarr resolution stays available even with mDNS and
            // DHT off; it only resolves peer IDs that already carry a relay URL.
            .address_lookup(PkarrResolver::n0_dns())
            .address_lookup(DnsAddressLookup::n0_dns())
            .relay_mode(config.relay_mode.clone())
            .bind_addr(std::net::SocketAddr::from(([0, 0, 0, 0], config.bind_port)))?
            .bind()
            .await?;
        drop(mdns_events);
        if !matches!(config.relay_mode, RelayMode::Disabled) {
            match tokio::time::timeout(std::time::Duration::from_secs(15), endpoint.online()).await
            {
                Ok(()) => {}
                Err(_) => tracing::warn!("relay online() timed out after 15s; proceeding anyway"),
            }
        }
        if config.enable_dht {
            // Relay-only by default (privacy-preserving); publishing direct
            // addresses is opt-in and only meaningful with DHT enabled.
            let addr_filter = if config.publish_direct_addresses {
                AddrFilter::unfiltered()
            } else {
                AddrFilter::relay_only()
            };
            let dht = DhtAddressLookup::builder()
                .secret_key(endpoint.secret_key().clone())
                .addr_filter(addr_filter)
                .build()
                .context("build DHT address lookup")?;
            endpoint
                .address_lookup()
                .context("address lookup registry unavailable")?
                .add(dht);
        }
        // This is the sole production Storage construction site for this API.
        let storage = std::sync::Arc::new(
            Storage::open(&data_dir).map_err(|e| anyhow::anyhow!("open profile storage: {e}"))?,
        );
        let friends = crate::friends::FriendsStore::load_from_sqlite(&storage, &data_dir);
        let parts = DesktopRuntimeParts {
            endpoint,
            secret_key,
            storage,
            data_dir,
            friends,
            file_offer_registry: std::sync::Arc::new(std::sync::Mutex::new(
                crate::file_offer::FileOfferRegistry::new(),
            )),
            transfer_store: std::sync::Arc::new(
                crate::transfer_state_projection::TransferStateStore::new(256),
            ),
            outbound_item_labels: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
        };
        let (mut runtime, handles) = Self::start_with(parts).await?;
        runtime.profile_lock = Some(profile_lock);
        Ok((runtime, handles))
    }

    /// Construct and start the production protocol graph on the supplied endpoint.
    pub async fn start_with(parts: DesktopRuntimeParts) -> Result<(Self, DesktopRuntimeHandles)> {
        // BRT-008b residual ownership: inbox replay/pending callbacks (1st item)
        // and the blob provider consumer (3rd item) are now runtime-owned by
        // this constructor via `install_inbox_replay_callbacks` and
        // `consume_outbound_provider_events`. Remaining residuals:
        // RESIDUAL BRT-008b: src/bin/boru/main.rs:1833-1848 — inbox authorization callback closes over the live SQLite Storage and data_dir; supply these dependencies or move callback wiring with runtime construction.
        // RESIDUAL BRT-008b: screen-share channels are exposed via `DesktopRuntimeHandles`; only the Iced-specific receiver adoption (`calls_state`) remains in main until a runtime result is wired to app.
        use crate::{
            backfill::{BackfillProtocolHandler, BACKFILL_ALPN},
            catalogue_handler::CatalogueHandler,
            chat_core::friend_ping::{
                FriendPingManager, PingHandler, DEFAULT_CONNECT_TIMEOUT, DEFAULT_PING_INTERVAL,
                FRIEND_PING_ALPN,
            },
            companion_protocol::{
                CompanionPolicy, CompanionProtocolHandler, COMPANION_ALPN,
                COMPANION_DEFAULT_ENABLED,
            },
            file_access_handler::{FileAccessHandler, NonceStore},
            file_offer_protocol::{FileOfferProtocolHandler, FILE_OFFER_ALPN},
            inbox::{InboxHandle, InboxProtocol, INBOX_ALPN},
            protocol_version::CATALOGUE_ALPN,
            tunnel::{TunnelProtocol, BORU_TUNNEL_ALPN},
            whisper::{WhisperBuilder, WHISPER_ALPN},
        };
        use iroh_blobs::{
            provider::events::{ConnectMode, EventMask, EventSender, RequestMode},
            store::fs::FsStore,
            BlobsProtocol,
        };

        let DesktopRuntimeParts {
            endpoint,
            secret_key,
            storage,
            data_dir,
            friends,
            file_offer_registry,
            transfer_store,
            outbound_item_labels,
        } = parts;
        let runtime_data_dir = data_dir.clone();
        let local_public = secret_key.public();
        let gossip = Gossip::builder().spawn(endpoint.clone());
        let blobs = FsStore::load(data_dir.join("blobs")).await?;
        let (event_sender, provider_events) = EventSender::channel(
            128,
            EventMask {
                connected: ConnectMode::Notify,
                get: RequestMode::NotifyLog,
                get_many: RequestMode::NotifyLog,
                push: RequestMode::Disabled,
                observe: iroh_blobs::provider::events::ObserveMode::None,
                throttle: iroh_blobs::provider::events::ThrottleMode::None,
            },
        );
        let blobs_protocol = BlobsProtocol::new(&blobs, Some(event_sender));
        let (friend_mgr, friend_events) = FriendPingManager::spawn(
            endpoint.clone(),
            DEFAULT_PING_INTERVAL,
            DEFAULT_CONNECT_TIMEOUT,
        );
        let friend_events_rx = std::sync::Arc::new(tokio::sync::Mutex::new(friend_events));
        let message_store = crate::store::MessageStore::open(data_dir.join("message_store.db"))?;
        let backfill_handler =
            BackfillProtocolHandler::new(message_store.clone(), storage.clone(), local_public);
        let backfill_handle = crate::backfill::BackfillHandle::spawn(endpoint.clone());
        let whisper_builder = WhisperBuilder::new(endpoint.clone(), secret_key.clone());
        let whisper_handler = whisper_builder.protocol_handler();
        let (whisper_handle, whisper_events) = whisper_builder.spawn();
        let (inbox_handle, inbox_events) = InboxHandle::new();
        // Runtime construction owns the offline-replay callbacks: the same
        // helper the legacy binary path uses, so the two cannot drift.
        install_inbox_replay_callbacks(&inbox_handle, data_dir.clone()).await;
        let inbox_protocol =
            InboxProtocol::new(inbox_handle.inner()).with_secret_key(secret_key.clone());
        let catalogue = CatalogueHandler::new(
            storage.clone(),
            secret_key.clone(),
            local_public.to_string(),
            friends.clone(),
        );
        let file_access = FileAccessHandler::new(
            storage.clone(),
            secret_key.clone(),
            local_public.to_string(),
            friends,
            std::sync::Arc::new(NonceStore::new()),
            std::sync::Arc::new(blobs.clone().into()),
        );
        let file_offer =
            FileOfferProtocolHandler::new(file_offer_registry.clone(), transfer_store.clone());
        let tunnel_service = std::sync::Arc::new(
            crate::tunnel::service::TunnelService::with_enrollment_store(std::sync::Arc::new(
                crate::tunnel::enrollment::EnrollmentTokenStore::load_or_default(&data_dir),
            )),
        );
        let tunnel = TunnelProtocol::with_service(tunnel_service.clone(), local_public);
        let call_builder =
            crate::call::manager::CallBuilder::new(endpoint.clone(), secret_key.clone());
        let call_handler = call_builder.protocol_handler();
        let (call_handle, call_events_rx) = call_builder.spawn();
        let companion =
            CompanionProtocolHandler::new(CompanionPolicy::new(), COMPANION_DEFAULT_ENABLED);
        #[cfg(feature = "screen-sharing")]
        let screen_share = {
            let (events_tx, events_rx) = tokio::sync::mpsc::channel(32);
            let (media_tx, media_rx) = tokio::sync::mpsc::channel(64);
            let (audio_tx, audio_rx) = tokio::sync::mpsc::channel(32);
            let protocol = crate::screen_share::protocol::ScreenShareProtocol::with_channels(
                events_tx.clone(),
                media_tx,
                audio_tx,
            );
            (protocol, events_rx, media_rx, audio_rx, events_tx)
        };
        let router_builder = iroh::protocol::Router::builder(endpoint.clone())
            .accept(GOSSIP_ALPN, gossip.clone())
            .accept(iroh_blobs::ALPN, blobs_protocol)
            .accept(FRIEND_PING_ALPN, PingHandler)
            .accept(BACKFILL_ALPN, backfill_handler)
            .accept(WHISPER_ALPN, whisper_handler)
            .accept(INBOX_ALPN, inbox_protocol)
            .accept(CATALOGUE_ALPN, catalogue)
            .accept(crate::net::FILE_ACCESS_ALPN, file_access)
            .accept(FILE_OFFER_ALPN, file_offer)
            .accept(BORU_TUNNEL_ALPN, tunnel)
            .accept(crate::call::manager::CALL_ALPN, call_handler)
            .accept(COMPANION_ALPN, companion);
        #[cfg(feature = "screen-sharing")]
        let router_builder = router_builder.accept(
            crate::screen_share::protocol::SCREEN_SHARE_ALPN,
            screen_share.0.clone(),
        );
        let router = router_builder.spawn();
        let (ui_event_tx, ui_events) = broadcast::channel(256);
        let (sequenced_event_tx, _) = broadcast::channel(256);
        let event_journal = crate::ui_events::UiEventJournal::new(
            format!(
                "{}:{}",
                endpoint.id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ),
            4096,
        );
        let mut runtime = Self {
            endpoint: Some(endpoint),
            router: Some(router),
            gossip,
            message_store,
            secret_key,
            room_senders: std::sync::Arc::new(tokio::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
            #[cfg(any(test, feature = "test-seam", feature = "gui"))]
            broadcast_recorder: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            #[cfg(any(test, feature = "test-seam", feature = "gui"))]
            test_bootstrap_peers: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            room_pumps: Default::default(),
            room_members: Default::default(),
            storage,
            data_dir: runtime_data_dir,
            transfer_store: transfer_store.clone(),
            ui_event_tx,
            ui_events,
            event_journal,
            sequenced_event_tx,
            profile_lock: None,
            cancellation: CancellationToken::new(),
            workers: JoinSet::new(),
            stopped: false,
        };
        let handles = DesktopRuntimeHandles {
            blobs,
            file_offer_registry,
            transfer_store,
            outbound_item_labels,

            friend_mgr,
            friend_events_rx,
            backfill_handle,
            whisper_handle,
            whisper_events_rx: std::sync::Arc::new(tokio::sync::Mutex::new(whisper_events)),
            inbox_handle,
            inbox_events_rx: std::sync::Arc::new(tokio::sync::Mutex::new(inbox_events)),
            tunnel_service,
            call_handle,
            call_events_rx: std::sync::Arc::new(tokio::sync::Mutex::new(call_events_rx)),
            #[cfg(feature = "screen-sharing")]
            screen_share: screen_share.0,
            #[cfg(feature = "screen-sharing")]
            screen_share_events: screen_share.1,
            #[cfg(feature = "screen-sharing")]
            screen_share_media: screen_share.2,
            #[cfg(feature = "screen-sharing")]
            screen_share_audio: screen_share.3,
            #[cfg(feature = "screen-sharing")]
            screen_share_events_tx: screen_share.4,
        };
        // Each source has its own ordered pump; workers are runtime-owned and
        // cancellation-aware, so startup never waits for protocol traffic.
        runtime.pump_events("friend", handles.friend_events_rx.clone());
        runtime.pump_events("whisper", handles.whisper_events_rx.clone());
        runtime.pump_events("inbox", handles.inbox_events_rx.clone());
        runtime.pump_events("call", handles.call_events_rx.clone());
        // Replay durable room broadcasts from SQLite. Gossip has no recipient
        // ACK, so successful publication remains queued/unconfirmed.
        let retry_storage = runtime.storage.clone();
        let retry_session = runtime.room_sender_session();
        runtime.spawn_worker(move |cancel| async move {
            room_outbox_retry_loop(retry_storage, retry_session, cancel).await;
        });
        // Runtime construction owns the outbound blob-provider consumer: it
        // projects served transfers into the live store and the durable
        // activity table. Registered as a tracked worker so shutdown cancels
        // and joins it with the other pumps.
        let consumer_store = handles.transfer_store.clone();
        let consumer_labels = handles.outbound_item_labels.clone();
        let consumer_storage = runtime.storage.clone();
        runtime.spawn_worker(move |cancel| {
            consume_outbound_provider_events(
                provider_events,
                consumer_store,
                consumer_labels,
                Some(consumer_storage),
                local_public,
                Some(cancel),
            )
        });
        Ok((runtime, handles))
    }

    fn pump_events<T>(
        &mut self,
        source: &'static str,
        receiver: std::sync::Arc<tokio::sync::Mutex<tokio::sync::mpsc::Receiver<T>>>,
    ) where
        T: std::fmt::Debug + Send + 'static,
    {
        let tx = self.ui_event_tx.clone();
        let journal = self.event_journal.clone();
        let sequenced_tx = self.sequenced_event_tx.clone();
        self.spawn_worker(move |cancel| async move {
            let mut receiver = receiver.lock().await;
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    event = receiver.recv() => match event {
                        Some(_event) => {
                            let event = UiEvent::ProtocolEvent {
                                source,
                                detail: "state changed; refresh the authoritative projection".into(),
                            };
                            let item = journal.append(event.clone());
                            let _ = sequenced_tx.send(item);
                            let _ = tx.send(event);
                        }
                        None => break,
                    }
                }
            }
        });
    }

    /// Start a headless-capable runtime using an ephemeral network identity.
    ///
    /// The default Iroh preset (including relay behavior) is retained; bind port
    /// zero asks the operating system for an available port.
    pub async fn start(data_dir: impl AsRef<Path>) -> Result<Self> {
        let runtime_data_dir = data_dir.as_ref().to_path_buf();
        let profile_lock = ProfileLock::acquire(data_dir.as_ref())?;
        let storage = std::sync::Arc::new(Storage::open(data_dir.as_ref())?);
        let secret_key = iroh::SecretKey::generate();
        let message_store =
            crate::store::MessageStore::open(runtime_data_dir.join("message_store.db"))?;
        let endpoint = Endpoint::builder(presets::N0)
            .secret_key(secret_key.clone())
            .relay_mode(RelayMode::Default)
            .bind()
            .await?;
        let gossip = Gossip::builder().spawn(endpoint.clone());
        let router = iroh::protocol::Router::builder(endpoint.clone())
            .accept(GOSSIP_ALPN, gossip.clone())
            .spawn();
        let (ui_event_tx, ui_events) = broadcast::channel(256);
        let (sequenced_event_tx, _) = broadcast::channel(256);
        let event_journal = crate::ui_events::UiEventJournal::new(
            format!(
                "{}:{}",
                endpoint.id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ),
            4096,
        );
        Ok(Self {
            endpoint: Some(endpoint),
            router: Some(router),
            gossip,
            message_store,
            secret_key,
            room_senders: std::sync::Arc::new(tokio::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
            #[cfg(any(test, feature = "test-seam", feature = "gui"))]
            broadcast_recorder: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            #[cfg(any(test, feature = "test-seam", feature = "gui"))]
            test_bootstrap_peers: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            room_pumps: Default::default(),
            room_members: Default::default(),
            storage,
            data_dir: runtime_data_dir,
            transfer_store: std::sync::Arc::new(
                crate::transfer_state_projection::TransferStateStore::new(256),
            ),
            ui_event_tx,
            ui_events,
            event_journal,
            sequenced_event_tx,
            profile_lock: Some(profile_lock),
            cancellation: CancellationToken::new(),
            workers: JoinSet::new(),
            stopped: false,
        })
    }

    /// Access the endpoint while the runtime is active.
    pub fn endpoint(&self) -> &Endpoint {
        self.endpoint.as_ref().expect("runtime is active")
    }

    /// Access the gossip service while the runtime is active.
    pub fn gossip(&self) -> &Gossip {
        &self.gossip
    }

    /// Return the shared SQLite message store.
    pub fn message_store(&self) -> crate::store::MessageStore {
        self.message_store.clone()
    }

    /// Build conversation commands over this runtime's stores and identity.
    pub fn application_commands(&self) -> ApplicationCommands {
        ApplicationCommands::new(ConversationApplicationService::new(
            self.message_store(),
            (*self.storage).clone(),
            self.secret_key.clone(),
            self.endpoint().id(),
        ))
    }

    /// Mark a conversation read and return its previous unread count.
    pub fn mark_read(&self, conversation_id: &[u8; 32]) -> n0_error::Result<Option<u32>> {
        let before = self.message_store.get_unread_count(conversation_id)?;
        let previous = self.message_store.mark_conversation_read(conversation_id)?;
        let after = self.message_store.get_unread_count(conversation_id)?;
        if before != after {
            let _ = self.publish_ui_event(UiEvent::UnreadChanged {
                room_id: *conversation_id,
                unread_count: after.unwrap_or(0),
            });
        }
        Ok(previous)
    }

    /// Subscribe to a room once and retain an owned sender.
    pub async fn join_room(&self, conversation_id: [u8; 32]) -> Result<()> {
        self.room_sender_session().join(conversation_id).await
    }

    /// Broadcast encoded protocol bytes to a room, joining it when needed.
    pub async fn broadcast_room(&self, conversation_id: [u8; 32], encoded: Vec<u8>) -> Result<()> {
        self.room_sender_session()
            .broadcast(conversation_id, encoded)
            .await
    }

    /// Clone an owned handle to this runtime's room subscriptions.
    ///
    /// Asynchronous room work must not hold the runtime mutex (a std guard held
    /// across `.await` makes command futures non-`Send`), so callers clone this
    /// handle out and use it after releasing the runtime lock.
    pub(crate) fn room_members(
        &self,
    ) -> std::collections::HashMap<crate::TopicId, std::collections::HashSet<iroh::EndpointId>>
    {
        self.room_members.lock().unwrap().clone()
    }

    /// Clone an owned handle to this runtime's room subscriptions.
    ///
    /// Asynchronous room work must not hold the runtime mutex (a std guard held
    /// across `.await` makes command futures non-`Send`), so callers clone this
    /// handle out and use it after releasing the runtime lock.
    pub fn room_sender_session(&self) -> RoomSenderSession {
        RoomSenderSession {
            gossip: self.gossip.clone(),
            senders: self.room_senders.clone(),
            #[cfg(any(test, feature = "test-seam", feature = "gui"))]
            broadcast_recorder: self.broadcast_recorder.clone(),
            pumps: self.room_pumps.clone(),
            members: self.room_members.clone(),
            message_store: self.message_store.clone(),
            local_user_id: *self.secret_key.public().as_bytes(),
            cancellation: self.cancellation.child_token(),
            publisher: RoomEventPublisher {
                tx: self.ui_event_tx.clone(),
                journal: self.event_journal.clone(),
                sequenced_tx: self.sequenced_event_tx.clone(),
            },
            #[cfg(any(test, feature = "test-seam", feature = "gui"))]
            test_bootstrap_peers: self.test_bootstrap_peers.clone(),
        }
    }

    /// Access the shared SQLite store.
    pub fn storage(&self) -> &std::sync::Arc<Storage> {
        &self.storage
    }

    /// Read the persisted conversation catalog.
    pub fn conversations(&self) -> crate::conversations::ConversationStore {
        crate::conversations::ConversationStore::load_from_sqlite(&self.storage, &self.data_dir)
    }

    /// Read current transfer projection records.
    pub fn transfer_snapshot(&self) -> Vec<crate::transfer_state_projection::TransferRecord> {
        self.transfer_store.snapshot()
    }

    /// Read the configured user profile, if available.
    pub fn profile_snapshot(&self) -> Option<crate::user_profile::UserProfile> {
        crate::user_profile::UserProfileStore::load(&self.data_dir, self.endpoint().id())
            .ok()
            .map(|store| store.profile().clone())
    }

    /// Subscribe to core persistence/UI events.
    pub fn subscribe_ui_events(&self) -> broadcast::Receiver<UiEvent> {
        self.ui_event_tx.subscribe()
    }

    /// Subscribe to live events for snapshot-then-replay reconciliation.
    pub fn subscribe_sequenced_ui_events(
        &self,
    ) -> broadcast::Receiver<crate::ui_events::SequencedUiEvent> {
        self.sequenced_event_tx.subscribe()
    }

    /// Read the revision watermark paired with the next authoritative snapshot.
    pub fn event_revision(&self) -> u64 {
        self.event_journal.revision()
    }

    /// Read a runtime-scoped cursor for snapshot/replay across reconnects.
    pub fn event_cursor(&self) -> crate::ui_events::EventCursor {
        self.event_journal.cursor()
    }

    /// Replay events from a cursor; epoch changes and overflow require resnapshot.
    pub fn replay_ui_events_from(
        &self,
        cursor: &crate::ui_events::EventCursor,
    ) -> crate::ui_events::ReplayResult {
        self.event_journal.replay_cursor(cursor)
    }

    /// Replay events after a snapshot watermark; overflow requires resnapshot.
    pub fn replay_ui_events_after(&self, revision: u64) -> crate::ui_events::ReplayResult {
        self.event_journal.replay_after(revision)
    }

    /// Publish a core state-change event to frontend subscribers.
    pub fn publish_ui_event(
        &self,
        event: UiEvent,
    ) -> Result<usize, broadcast::error::SendError<UiEvent>> {
        let item = self.event_journal.append(event.clone());
        let _ = self.sequenced_event_tx.send(item);
        self.ui_event_tx.send(event)
    }

    /// Receive events through this runtime's event-pump subscription.
    pub fn ui_events(&mut self) -> &mut broadcast::Receiver<UiEvent> {
        &mut self.ui_events
    }

    /// Cancellation token for runtime-owned background workers.
    pub fn cancellation_token(&self) -> CancellationToken {
        self.cancellation.child_token()
    }

    /// Spawn a persistent worker whose lifetime is tied to this runtime.
    /// The worker must observe its cancellation token and terminate promptly.
    pub fn spawn_worker<F, Fut>(&mut self, worker: F)
    where
        F: FnOnce(CancellationToken) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        assert!(!self.stopped, "cannot spawn workers after runtime shutdown");
        let token = self.cancellation.child_token();
        self.workers.spawn(worker(token));
    }

    /// Number of runtime-owned workers that have not yet been joined.
    pub fn active_worker_count(&self) -> usize {
        self.workers.len()
    }

    /// Stop workers, router, and endpoint in order. Repeated calls are harmless.
    pub async fn stop(&mut self) -> Result<()> {
        if self.stopped {
            return Ok(());
        }
        self.stopped = true;
        let mut shutdown_error = None;
        // Stop accepting protocol traffic before cancelling and joining pumps.
        if let Some(router) = self.router.take() {
            if let Err(error) = router.shutdown().await {
                shutdown_error = Some(error);
            }
        }
        self.cancellation.cancel();
        // Room pumps are cancellation-aware but are joined here so shutdown
        // never returns while a pump may still write to the store.
        let pumps: Vec<tokio::task::JoinHandle<()>> = {
            let mut pumps = self.room_pumps.lock().await;
            pumps.drain().map(|(_topic, handle)| handle).collect()
        };
        for handle in pumps {
            let abort = handle.abort_handle();
            if tokio::time::timeout(std::time::Duration::from_secs(2), handle)
                .await
                .is_err()
            {
                abort.abort();
            }
        }
        while self.workers.join_next().await.is_some() {}
        self.room_members.lock().unwrap().clear();
        if let Some(endpoint) = self.endpoint.take() {
            endpoint.close().await;
        }
        // Unlock only after all network resources are released.
        self.profile_lock.take();
        if let Some(error) = shutdown_error {
            return Err(error.into());
        }
        Ok(())
    }
}

#[cfg(test)]
fn room_outbox_retry_delay(retry_count: u32, base_backoff_ms: u64, max_backoff_ms: u64) -> u64 {
    base_backoff_ms
        .saturating_mul(1u64 << retry_count.min(20))
        .min(max_backoff_ms)
}

/// Retry topic-level room broadcasts persisted in `outgoing_messages`.
/// Gossip has no recipient ACK, so successful transport publication remains
/// queued/unconfirmed and must never be projected as `Delivered`.
async fn room_outbox_retry_loop(
    storage: std::sync::Arc<Storage>,
    session: RoomSenderSession,
    cancel: CancellationToken,
) {
    room_outbox_retry_loop_impl(
        storage, session, cancel,
        std::time::Duration::from_secs(1), 2_000, 300_000, 10,
    ).await;
}

#[cfg(test)]
async fn room_outbox_retry_loop_with_policy(
    storage: std::sync::Arc<Storage>,
    session: RoomSenderSession,
    cancel: CancellationToken,
    poll: std::time::Duration,
    base_backoff_ms: u64,
    max_backoff_ms: u64,
    max_attempts: u32,
) {
    room_outbox_retry_loop_impl(storage, session, cancel, poll, base_backoff_ms, max_backoff_ms, max_attempts).await;
}

async fn room_outbox_retry_loop_impl(
    storage: std::sync::Arc<Storage>,
    session: RoomSenderSession,
    cancel: CancellationToken,
    poll: std::time::Duration,
    base_backoff_ms: u64,
    max_backoff_ms: u64,
    max_attempts: u32,
) {
    let mut interval = tokio::time::interval(poll);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = interval.tick() => {}
        }
        let rows = match storage.list_pending_outgoing() {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!("room outbox query failed: {error}");
                continue;
            }
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        for row in rows {
            // updated_at_ms persists the backoff schedule across sleep/restart.
            let delay = base_backoff_ms
                .saturating_mul(1u64 << row.retry_count.min(20))
                .min(max_backoff_ms);
            if row.retry_count > 0 && now.saturating_sub(row.updated_at_ms) < delay {
                continue;
            }
            // Restore the gossip subscription after restart before checking for
            // a live neighbor. This also keeps its receiver pump alive.
            let conversation_id = *row.topic.as_bytes();
            if let Err(error) = session.join(conversation_id).await {
                tracing::debug!(
                    event_id = row.event_id,
                    "room outbox subscription deferred: {error}"
                );
                continue;
            }
            // A lack of neighbors is not a delivery failure or an attempt:
            // preserve the queued row and wait for the room's NeighborUp event.
            if !session.has_neighbors(&row.topic) {
                continue;
            }
            if row.retry_count >= max_attempts {
                if let Err(error) = storage.update_outgoing_delivery_state(row.event_id, "failed") {
                    tracing::warn!(
                        event_id = row.event_id,
                        "mark room outbox terminal failure: {error}"
                    );
                }
                continue;
            }
            if let Err(error) = session.broadcast(conversation_id, row.signed_bytes).await {
                tracing::debug!(
                    event_id = row.event_id,
                    "room outbox broadcast deferred: {error}"
                );
            }
            if let Err(error) = storage.increment_outgoing_retry(row.event_id) {
                tracing::warn!(event_id = row.event_id, "record room outbox retry: {error}");
            }
        }
    }
}

/// Every served blob request becomes an `Outbound` transfer record in the
/// live `TransferStateStore` (the "Peers Downloading from Me" panel) and a
/// privacy-filtered lifecycle event in the durable `transfer_activity`
/// table (the Activity Log's "By others" view). Progress checkpoints are fed
/// to the live store but intentionally NOT persisted, so a long upload cannot
/// flood the bounded activity table with thousands of rows.
pub fn spawn_outbound_provider_consumer(
    runtime: &tokio::runtime::Handle,
    rx: tokio::sync::mpsc::Receiver<iroh_blobs::provider::events::ProviderMessage>,
    store: std::sync::Arc<crate::transfer_state_projection::TransferStateStore>,
    item_labels: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
    storage: Option<std::sync::Arc<crate::storage::Storage>>,
    local_public: iroh::PublicKey,
    cancel: Option<tokio_util::sync::CancellationToken>,
) {
    let task_handle = runtime.clone();
    task_handle.spawn(consume_outbound_provider_events(
        rx,
        store,
        item_labels,
        storage,
        local_public,
        cancel,
    ));
}

/// Drive the outbound blob-provider event stream to completion.
///
/// Split out from [`spawn_outbound_provider_consumer`] so runtime
/// construction can own the task through `DesktopRuntime::spawn_worker`
/// (cancellation-aware and joined on shutdown), while the legacy binary
/// startup path keeps a plain handle spawn with identical behaviour.
pub(crate) async fn consume_outbound_provider_events(
    mut rx: tokio::sync::mpsc::Receiver<iroh_blobs::provider::events::ProviderMessage>,
    store: std::sync::Arc<crate::transfer_state_projection::TransferStateStore>,
    item_labels: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
    storage: Option<std::sync::Arc<crate::storage::Storage>>,
    local_public: iroh::PublicKey,
    cancel: Option<tokio_util::sync::CancellationToken>,
) {
    use crate::diagnostics::{event_names, TransferLifecycleEvent};
    use crate::transfer_state_projection::{EventName, TransferDirection, TransferEvent};
    use iroh_blobs::provider::events::{ProviderMessage, RequestUpdate};
    // Nested spawns inside the event handlers must not borrow the caller's
    // handle across the 'static task boundary.
    let task_handle = tokio::runtime::Handle::current();
    let mut peers: std::collections::HashMap<u64, String> = std::collections::HashMap::new();
    let mut transfers: std::collections::HashMap<(u64, u64), String> =
        std::collections::HashMap::new();
    loop {
        let msg = match recv_provider_event(&mut rx, cancel.as_ref()).await {
            Some(msg) => msg,
            None => break,
        };
        match msg {
            // The EventMask requests ConnectMode::Notify, so the plain
            // ClientConnected variant is not expected; both variants carry
            // the same fields (Notify<T> derefs to T).
            ProviderMessage::ClientConnected(msg) => {
                if let Some(peer) = msg.inner.endpoint_id {
                    peers.insert(msg.inner.connection_id, peer.to_string());
                }
            }
            // Notify wrapper derefs to the same ClientConnected payload.
            ProviderMessage::ClientConnectedNotify(msg) => {
                if let Some(peer) = msg.inner.endpoint_id {
                    peers.insert(msg.inner.connection_id, peer.to_string());
                }
            }
            ProviderMessage::ConnectionClosed(msg) => {
                if let Some(peer) = peers.get(&msg.inner.connection_id).cloned() {
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    store.disconnect_peer(&peer, now_ms);
                }
                peers.remove(&msg.inner.connection_id);
                transfers.retain(|(conn, _), _| *conn != msg.inner.connection_id);
            }
            ProviderMessage::GetRequestReceivedNotify(msg) => {
                let key = (msg.inner.connection_id, msg.inner.request_id);
                let transfer_id = transfers
                    .entry(key)
                    .or_insert_with(|| {
                        format!("serve:{}-{}", msg.inner.connection_id, msg.inner.request_id)
                    })
                    .clone();
                let peer_id = peers.get(&msg.inner.connection_id).cloned();
                let mut update_rx = msg.rx;
                let store = store.clone();
                let item_labels = item_labels.clone();
                let storage = storage.clone();
                task_handle.spawn(async move {
                    let mut sequence = 0u64;
                    let mut current_hash: Option<String> = None;
                    let mut current_total: Option<u64> = None;
                    while let Ok(Some(update)) = update_rx.recv().await {
                        sequence += 1;
                        let now_ms = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                        let (kind, bytes, total_bytes, error): (
                            EventName,
                            u64,
                            Option<u64>,
                            Option<String>,
                        ) = match update {
                            RequestUpdate::Started(started) => {
                                let hash_hex = started.hash.to_string();
                                if let Ok(mut labels) = item_labels.lock() {
                                    labels.entry(hash_hex.clone()).or_insert_with(|| {
                                        storage
                                            .as_ref()
                                            .and_then(|stg| {
                                                stg.get_shared_file(
                                                    &local_public.to_string(),
                                                    &hash_hex,
                                                )
                                                .ok()
                                                .flatten()
                                            })
                                            .map(|row| row.display_filename)
                                            .unwrap_or_else(|| {
                                                let prefix: String =
                                                    hash_hex.chars().take(12).collect();
                                                format!("file {prefix}…")
                                            })
                                    });
                                }
                                current_hash = Some(hash_hex.clone());
                                current_total = Some(started.size);
                                (EventName::Started, 0, Some(started.size), None)
                            }
                            RequestUpdate::Progress(progress) => (
                                EventName::Progress,
                                progress.end_offset,
                                current_total,
                                None,
                            ),
                            RequestUpdate::Completed(completed) => (
                                EventName::Completed,
                                completed.stats.payload_bytes_sent,
                                None,
                                None,
                            ),
                            RequestUpdate::Aborted(_) => (
                                EventName::Failed,
                                0,
                                None,
                                Some("Transfer aborted before completion".to_string()),
                            ),
                        };
                        let event = TransferEvent {
                            event_id: format!("serve:{transfer_id}:{sequence}:{now_ms}"),
                            transfer_id: transfer_id.clone(),
                            item_id: current_hash.clone().unwrap_or_default(),
                            direction: TransferDirection::Outbound,
                            peer_id: peer_id.clone(),
                            sequence,
                            attempt: 1,
                            occurred_at_ms: now_ms,
                            kind: kind.clone(),
                            bytes,
                            total_bytes,
                            error: error.clone(),
                        };
                        let is_progress = matches!(kind, EventName::Progress);
                        store.publish(event);
                        // Durable activity: persist non-progress lifecycle
                        // points with direction=outbound. Progress is live
                        // only, so the bounded table stays useful.
                        if !is_progress {
                            let (event_name, payload) = match kind {
                                EventName::Started => (
                                    event_names::TRANSFER_STARTED,
                                    Some(serde_json::json!({
                                        "direction": "outbound",
                                        "total_bytes": current_total.unwrap_or(0),
                                    })),
                                ),
                                EventName::Completed => (
                                    event_names::COMPLETION,
                                    Some(serde_json::json!({
                                        "direction": "outbound",
                                        "bytes_transferred": bytes,
                                    })),
                                ),
                                EventName::Failed => (
                                    event_names::FAILURE,
                                    Some(serde_json::json!({
                                        "direction": "outbound",
                                        "error_category": "protocol_error",
                                        "reason": error.unwrap_or_default(),
                                    })),
                                ),
                                _ => (event_names::TRANSFER_STARTED, None),
                            };
                            if let Some(stg) = storage.as_ref() {
                                let _ = stg.record_transfer_activity(&TransferLifecycleEvent {
                                    schema_version: 1,
                                    event_id: format!("serve:{transfer_id}:{sequence}:{now_ms}"),
                                    event_name: event_name.to_string(),
                                    transfer_id: transfer_id.clone(),
                                    sequence,
                                    occurred_at_ms: now_ms,
                                    attempt: 1,
                                    payload,
                                });
                            }
                        }
                    }
                });
            }
            ProviderMessage::GetManyRequestReceivedNotify(msg) => {
                let key = (msg.inner.connection_id, msg.inner.request_id);
                let transfer_id = transfers
                    .entry(key)
                    .or_insert_with(|| {
                        format!("serve:{}-{}", msg.inner.connection_id, msg.inner.request_id)
                    })
                    .clone();
                let peer_id = peers.get(&msg.inner.connection_id).cloned();
                let mut update_rx = msg.rx;
                let store = store.clone();
                let item_labels = item_labels.clone();
                let storage = storage.clone();
                task_handle.spawn(async move {
                    let mut sequence = 0u64;
                    let mut current_hash: Option<String> = None;
                    let mut current_total: Option<u64> = None;
                    while let Ok(Some(update)) = update_rx.recv().await {
                        sequence += 1;
                        let now_ms = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                        let (kind, bytes, total_bytes, error): (
                            EventName,
                            u64,
                            Option<u64>,
                            Option<String>,
                        ) = match update {
                            RequestUpdate::Started(started) => {
                                let hash_hex = started.hash.to_string();
                                if let Ok(mut labels) = item_labels.lock() {
                                    labels.entry(hash_hex.clone()).or_insert_with(|| {
                                        storage
                                            .as_ref()
                                            .and_then(|stg| {
                                                stg.get_shared_file(
                                                    &local_public.to_string(),
                                                    &hash_hex,
                                                )
                                                .ok()
                                                .flatten()
                                            })
                                            .map(|row| row.display_filename)
                                            .unwrap_or_else(|| {
                                                let prefix: String =
                                                    hash_hex.chars().take(12).collect();
                                                format!("file {prefix}…")
                                            })
                                    });
                                }
                                current_hash = Some(hash_hex.clone());
                                current_total = Some(started.size);
                                (EventName::Started, 0, Some(started.size), None)
                            }
                            RequestUpdate::Progress(progress) => (
                                EventName::Progress,
                                progress.end_offset,
                                current_total,
                                None,
                            ),
                            RequestUpdate::Completed(completed) => (
                                EventName::Completed,
                                completed.stats.payload_bytes_sent,
                                None,
                                None,
                            ),
                            RequestUpdate::Aborted(_) => (
                                EventName::Failed,
                                0,
                                None,
                                Some("Transfer aborted before completion".to_string()),
                            ),
                        };
                        let event = TransferEvent {
                            event_id: format!("serve:{transfer_id}:{sequence}:{now_ms}"),
                            transfer_id: transfer_id.clone(),
                            item_id: current_hash.clone().unwrap_or_default(),
                            direction: TransferDirection::Outbound,
                            peer_id: peer_id.clone(),
                            sequence,
                            attempt: 1,
                            occurred_at_ms: now_ms,
                            kind: kind.clone(),
                            bytes,
                            total_bytes,
                            error: error.clone(),
                        };
                        let is_progress = matches!(kind, EventName::Progress);
                        store.publish(event);
                        // Durable activity: persist non-progress lifecycle
                        // points with direction=outbound. Progress is live
                        // only, so the bounded table stays useful.
                        if !is_progress {
                            let (event_name, payload) = match kind {
                                EventName::Started => (
                                    event_names::TRANSFER_STARTED,
                                    Some(serde_json::json!({
                                        "direction": "outbound",
                                        "total_bytes": current_total.unwrap_or(0),
                                    })),
                                ),
                                EventName::Completed => (
                                    event_names::COMPLETION,
                                    Some(serde_json::json!({
                                        "direction": "outbound",
                                        "bytes_transferred": bytes,
                                    })),
                                ),
                                EventName::Failed => (
                                    event_names::FAILURE,
                                    Some(serde_json::json!({
                                        "direction": "outbound",
                                        "error_category": "protocol_error",
                                        "reason": error.unwrap_or_default(),
                                    })),
                                ),
                                _ => (event_names::TRANSFER_STARTED, None),
                            };
                            if let Some(stg) = storage.as_ref() {
                                let _ = stg.record_transfer_activity(&TransferLifecycleEvent {
                                    schema_version: 1,
                                    event_id: format!("serve:{transfer_id}:{sequence}:{now_ms}"),
                                    event_name: event_name.to_string(),
                                    transfer_id: transfer_id.clone(),
                                    sequence,
                                    occurred_at_ms: now_ms,
                                    attempt: 1,
                                    payload,
                                });
                            }
                        }
                    }
                });
            }
            _ => {}
        }
    }
}

/// Await the next provider event, honouring an optional cancellation token.
///
/// `None` for `cancel` keeps the legacy binary behaviour exactly: the loop
/// runs until the provider event channel closes.
async fn recv_provider_event<T>(
    rx: &mut tokio::sync::mpsc::Receiver<T>,
    cancel: Option<&tokio_util::sync::CancellationToken>,
) -> Option<T> {
    match cancel {
        None => rx.recv().await,
        Some(token) => tokio::select! {
            _ = token.cancelled() => None,
            msg = rx.recv() => msg,
        },
    }
}

/// Install the offline-replay callbacks on an inbox handle.
///
/// Single implementation shared by runtime construction (`start_with`) and the
/// legacy binary startup path, so the served-ID replay guard and the pending
/// page provider can never drift between the two.
///
/// - `set_record_sync_served_fn` records message IDs only after the requester
///   acknowledges each `SyncResponse`.
/// - `set_pending_fn` serves reconnect sync from the durable mailbox owner,
///   filtering out IDs already served via a previous response.
pub async fn install_inbox_replay_callbacks(
    handle: &crate::inbox::InboxHandle,
    data_dir: std::path::PathBuf,
) {
    use crate::inbox::{inbox_message_id, InboxMessageId};
    use crate::mailbox::{MailboxStore, MAX_SYNC_ENVELOPES};
    use std::collections::HashSet;

    let served_ids: std::sync::Arc<std::sync::Mutex<HashSet<InboxMessageId>>> =
        std::sync::Arc::new(std::sync::Mutex::new(HashSet::new()));

    let served_ids_for_record = served_ids.clone();
    handle
        .set_record_sync_served_fn(Some(std::sync::Arc::new(move |_peer, msg_ids| {
            let mut set = served_ids_for_record.lock().unwrap();
            for id in msg_ids {
                set.insert(*id);
            }
            Ok(())
        })))
        .await;

    let mailbox_data_dir = data_dir;
    let served_ids_for_filter = served_ids.clone();
    handle
        .set_pending_fn(Some(std::sync::Arc::new(move |requester, since_ms| {
            let mut page = MailboxStore::load(&mailbox_data_dir)
                .ok()
                .flatten()
                .map(|mut store| store.pending_for_recipient_since(requester, since_ms))
                .unwrap_or_default();
            // Filter out envelopes already served via a previous SyncResponse
            // (replay protection). The same inbox_message_id hash is used when
            // recording served IDs and when filtering, so dedup is consistent.
            let served = served_ids_for_filter.lock().unwrap();
            page.retain(|env| {
                let bytes = postcard::to_stdvec(env).expect("envelope encoding cannot fail");
                !served.contains(&inbox_message_id(&bytes))
            });
            drop(served);
            // Best-effort has_more signal; true pagination requires the
            // SQLite-backed provider.
            let has_more = page.len() >= MAX_SYNC_ENVELOPES;
            (page, has_more)
        })))
        .await;
}

#[cfg(test)]
mod tests {
    use super::{update_room_members, DesktopRuntime};

    #[test]
    fn room_outbox_retry_backoff_is_exponential_and_capped() {
        assert_eq!(super::room_outbox_retry_delay(0, 2_000, 300_000), 2_000);
        assert_eq!(super::room_outbox_retry_delay(1, 2_000, 300_000), 4_000);
        assert_eq!(super::room_outbox_retry_delay(3, 2_000, 300_000), 16_000);
        assert_eq!(super::room_outbox_retry_delay(20, 2_000, 300_000), 300_000);
    }

    #[test]
    fn room_members_neighbor_up_increments_count_and_duplicate_is_idempotent() {
        let members = std::sync::Mutex::new(std::collections::HashMap::new());
        let topic = crate::TopicId::from_bytes([201; 32]);
        let peer = iroh::EndpointId::from(iroh::SecretKey::generate().public());
        update_room_members(&members, topic, &crate::api::Event::NeighborUp(peer));
        assert_eq!(members.lock().unwrap().get(&topic).unwrap().len(), 1);
        update_room_members(&members, topic, &crate::api::Event::NeighborUp(peer));
        assert_eq!(members.lock().unwrap().get(&topic).unwrap().len(), 1);
    }

    #[test]
    fn room_members_neighbor_down_decrements_count_without_underflow() {
        let members = std::sync::Mutex::new(std::collections::HashMap::new());
        let topic = crate::TopicId::from_bytes([201; 32]);
        let peer = iroh::EndpointId::from(iroh::SecretKey::generate().public());
        let unseen = iroh::EndpointId::from(iroh::SecretKey::generate().public());
        update_room_members(&members, topic, &crate::api::Event::NeighborUp(peer));
        update_room_members(&members, topic, &crate::api::Event::NeighborDown(unseen));
        assert_eq!(members.lock().unwrap().get(&topic).unwrap().len(), 1);
        update_room_members(&members, topic, &crate::api::Event::NeighborDown(peer));
        assert_eq!(members.lock().unwrap().get(&topic).unwrap().len(), 0);
    }

    #[test]
    fn room_members_unknown_topic_has_no_recorded_count() {
        let members: std::sync::Mutex<
            std::collections::HashMap<crate::TopicId, std::collections::HashSet<iroh::EndpointId>>,
        > = std::sync::Mutex::new(std::collections::HashMap::new());
        let topic = crate::TopicId::from_bytes([202; 32]);
        assert_eq!(
            members.lock().unwrap().get(&topic).map(|peers| peers.len()),
            None
        );
    }

    #[test]
    fn room_members_room_close_clears_topic_set() {
        let members = std::sync::Mutex::new(std::collections::HashMap::new());
        let topic = crate::TopicId::from_bytes([201; 32]);
        let peer = iroh::EndpointId::from(iroh::SecretKey::generate().public());
        update_room_members(&members, topic, &crate::api::Event::NeighborUp(peer));
        members.lock().unwrap().remove(&topic);
        assert_eq!(members.lock().unwrap().get(&topic), None);
    }

    #[tokio::test]
    async fn broadcast_recorder_captures_topic_payload_and_clears() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = DesktopRuntime::start(dir.path())
            .await
            .expect("runtime starts");
        let session = runtime.room_sender_session();
        let topic_bytes = [91u8; 32];
        let payload = b"encoded test payload".to_vec();

        session
            .broadcast(topic_bytes, payload.clone())
            .await
            .expect("broadcast succeeds");
        let recorder = session.recorded_broadcasts();
        let records = recorder.lock().unwrap();
        assert_eq!(
            records.as_slice(),
            &[(crate::TopicId::from_bytes(topic_bytes), payload)]
        );
        drop(records);

        runtime
            .broadcast_room([92u8; 32], b"second".to_vec())
            .await
            .expect("second broadcast succeeds");
        session.clear_recorded_broadcasts();
        assert!(recorder.lock().unwrap().is_empty());
    }

    async fn connected_outbox_runtimes(
        sender_dir: &std::path::Path,
        recipient_dir: &std::path::Path,
        conversation: [u8; 32],
    ) -> (
        DesktopRuntime,
        DesktopRuntime,
        iroh::PublicKey,
        iroh::address_lookup::memory::MemoryLookup,
    ) {
        use iroh::{address_lookup::memory::MemoryLookup, endpoint::presets, Endpoint, RelayMode};
        async fn build(dir: &std::path::Path, key: iroh::SecretKey, lookup: MemoryLookup) -> DesktopRuntime {
            let endpoint = Endpoint::builder(presets::Minimal).secret_key(key.clone())
                .relay_mode(RelayMode::Disabled)
                .bind_addr("127.0.0.1:0".parse::<std::net::SocketAddr>().unwrap()).unwrap().bind().await.unwrap();
            endpoint.address_lookup().unwrap().add(lookup.clone());
            lookup.set_endpoint_info(endpoint.addr());
            let parts = super::DesktopRuntimeParts {
                endpoint, secret_key: key, storage: std::sync::Arc::new(crate::storage::Storage::open(dir).unwrap()),
                data_dir: dir.to_path_buf(), friends: crate::friends::FriendsStore::empty_at(dir),
                file_offer_registry: std::sync::Arc::new(std::sync::Mutex::new(crate::file_offer::FileOfferRegistry::new())),
                transfer_store: std::sync::Arc::new(crate::transfer_state_projection::TransferStateStore::new(16)),
                outbound_item_labels: std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            };
            DesktopRuntime::start_with(parts).await.unwrap().0
        }
        let lookup = MemoryLookup::new();
        let mut recipient = build(recipient_dir, iroh::SecretKey::from_bytes(&[0x52;32]), lookup.clone()).await;
        let peer = recipient.endpoint().id();
        recipient.join_room(conversation).await.unwrap();
        let mut sender = build(sender_dir, iroh::SecretKey::from_bytes(&[0x51;32]), lookup.clone()).await;
        sender.room_sender_session().set_bootstrap_peers_for_test(vec![peer]);
        (sender, recipient, peer, lookup)
    }

    #[tokio::test]
    async fn room_outbox_retry_worker_respects_backoff_and_preserves_pending_row_on_reconnect() {
        let sender_dir = tempfile::tempdir().unwrap();
        let recipient_dir = tempfile::tempdir().unwrap();
        let conversation = [85u8; 32];
        let (mut sender, mut recipient, peer, lookup) = connected_outbox_runtimes(sender_dir.path(), recipient_dir.path(), conversation).await;
        let topic = crate::TopicId::from_bytes(conversation);
        sender.application_commands().send_message(crate::application_commands::SendMessage {
            idempotency_key: "retry-regression".into(), conversation_id: conversation,
            text: "retry me".into(), thread_target: None,
        });
        let row = sender.storage().list_outgoing_for_topic(&topic).unwrap().remove(0);
        let cancel = tokio_util::sync::CancellationToken::new();
        let worker = tokio::spawn(super::room_outbox_retry_loop_with_policy(
            std::sync::Arc::new(crate::storage::Storage::open(sender_dir.path()).unwrap()),
            sender.room_sender_session(), cancel.clone(), std::time::Duration::from_millis(10), 50, 50, 10));
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if sender.storage().list_outgoing_for_topic(&topic).unwrap()[0].retry_count > 0 { break; }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }).await.expect("worker retries connected pending row");
        let first_retry = sender.storage().list_outgoing_for_topic(&topic).unwrap()[0].retry_count;
        assert!(first_retry > 0);
        recipient.stop().await.unwrap();
        let disconnected = sender.storage().list_outgoing_for_topic(&topic).unwrap()[0].updated_at_ms;
        tokio::time::sleep(std::time::Duration::from_millis(70)).await;
        assert_eq!(sender.storage().list_outgoing_for_topic(&topic).unwrap()[0].retry_count, first_retry,
            "retry is held during exponential backoff while recipient is disconnected");
        cancel.cancel();
        worker.await.unwrap();
        sender.stop().await.unwrap();
        let (mut restarted_sender, mut restarted_recipient, restarted_peer, _lookup) =
            connected_outbox_runtimes(sender_dir.path(), recipient_dir.path(), conversation).await;
        let retry_cancel = tokio_util::sync::CancellationToken::new();
        let retry_worker = tokio::spawn(super::room_outbox_retry_loop_with_policy(
            std::sync::Arc::new(crate::storage::Storage::open(sender_dir.path()).unwrap()),
            restarted_sender.room_sender_session(), retry_cancel.clone(),
            std::time::Duration::from_millis(10), 50, 50, 10));
        restarted_sender.room_sender_session().set_bootstrap_peers_for_test(vec![restarted_peer]);
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if restarted_sender.storage().list_outgoing_for_topic(&topic).unwrap()[0].retry_count > first_retry { break; }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }).await.expect("worker retries pending row after genuine recipient reconnect");
        assert!(restarted_sender.storage().list_outgoing_for_topic(&topic).unwrap()[0].updated_at_ms >= disconnected);
        let pending = restarted_sender.storage().list_outgoing_for_topic(&topic).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].event_id, row.event_id);
        assert_eq!(pending[0].delivery_state, "queued");
        assert_ne!(restarted_sender.message_store().find_message_by_hash(&blake3::hash(&row.signed_bytes).into()).unwrap().unwrap().delivery_state, "delivered");
        retry_cancel.cancel(); retry_worker.await.unwrap();
        restarted_sender.stop().await.unwrap(); restarted_recipient.stop().await.unwrap();
    }

    #[tokio::test]
    async fn room_outbox_retry_worker_marks_failed_after_maximum_attempts() {
        let sender_dir = tempfile::tempdir().unwrap();
        let recipient_dir = tempfile::tempdir().unwrap();
        let conversation = [86u8; 32];
        let (mut sender, mut recipient, _, _) = connected_outbox_runtimes(sender_dir.path(), recipient_dir.path(), conversation).await;
        let topic = crate::TopicId::from_bytes(conversation);
        sender.application_commands().send_message(crate::application_commands::SendMessage {
            idempotency_key: "failure-regression".into(), conversation_id: conversation,
            text: "fail eventually".into(), thread_target: None,
        });
        let cancel = tokio_util::sync::CancellationToken::new();
        let worker = tokio::spawn(super::room_outbox_retry_loop_with_policy(
            std::sync::Arc::new(crate::storage::Storage::open(sender_dir.path()).unwrap()),
            sender.room_sender_session(), cancel.clone(), std::time::Duration::from_millis(10), 1, 1, 10));
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let rows = sender.storage().list_outgoing_for_topic(&topic).unwrap();
                if rows.first().is_some_and(|row| row.delivery_state == "failed") { break; }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }).await.expect("worker marks row Failed at attempt ceiling");
        let row = sender.storage().list_outgoing_for_topic(&topic).unwrap().remove(0);
        assert_eq!(row.delivery_state, "failed");
        assert_eq!(row.retry_count, 10);
        cancel.cancel(); worker.await.unwrap();
        sender.stop().await.unwrap(); recipient.stop().await.unwrap();
    }

    #[tokio::test]
    async fn duplicate_canonical_message_insertion_keeps_one_recipient_visible_entry() {
        let dir = tempfile::tempdir().unwrap();
        let mut runtime = DesktopRuntime::start(dir.path()).await.unwrap();
        let body = b"canonical duplicate";
        let hash = *blake3::hash(body).as_bytes();
        let conversation = [87u8; 32];
        let sender = [88u8; 32];
        let local = *runtime.endpoint().id().as_bytes();
        let store = runtime.message_store();
        assert!(store.insert_chat_message(&hash, &conversation, &sender, 1, "text", "same", Some(body), None, &local).unwrap());
        assert!(!store.insert_chat_message(&hash, &conversation, &sender, 1, "text", "same", Some(body), None, &local).unwrap());
        assert_eq!(store.get_messages_for_topic(&conversation, 10, 0).unwrap().len(), 1);
        runtime.stop().await.unwrap();
    }

    #[tokio::test]
    async fn room_outbox_crash_restart_replays_without_losing_pending_message() {
        use iroh::{address_lookup::memory::MemoryLookup, endpoint::presets, Endpoint, RelayMode};

        async fn build_runtime_for_test(
            dir: &std::path::Path,
            secret_key: iroh::SecretKey,
            lookup: MemoryLookup,
        ) -> (DesktopRuntime, super::DesktopRuntimeHandles) {
            let endpoint = Endpoint::builder(presets::Minimal)
                .secret_key(secret_key.clone())
                .relay_mode(RelayMode::Disabled)
                .bind_addr("127.0.0.1:0".parse::<std::net::SocketAddr>().unwrap())
                .unwrap()
                .bind()
                .await
                .unwrap();
            endpoint.address_lookup().unwrap().add(lookup.clone());
            lookup.set_endpoint_info(endpoint.addr());
            let storage = std::sync::Arc::new(crate::storage::Storage::open(dir).unwrap());
            let parts = super::DesktopRuntimeParts {
                endpoint,
                secret_key,
                storage,
                data_dir: dir.to_path_buf(),
                friends: crate::friends::FriendsStore::empty_at(dir),
                file_offer_registry: std::sync::Arc::new(std::sync::Mutex::new(
                    crate::file_offer::FileOfferRegistry::new(),
                )),
                transfer_store: std::sync::Arc::new(
                    crate::transfer_state_projection::TransferStateStore::new(16),
                ),
                outbound_item_labels: std::sync::Arc::new(std::sync::Mutex::new(
                    std::collections::HashMap::new(),
                )),
            };
            DesktopRuntime::start_with(parts).await.unwrap()
        }

        let sender_dir = tempfile::tempdir().unwrap();
        let recipient_dir = tempfile::tempdir().unwrap();
        let sender_key = iroh::SecretKey::from_bytes(&[0x41; 32]);
        let recipient_key = iroh::SecretKey::from_bytes(&[0x42; 32]);
        let lookup = MemoryLookup::new();
        let conversation = [84u8; 32];
        let topic = crate::TopicId::from_bytes(conversation);

        let (mut recipient, _recipient_handles) =
            build_runtime_for_test(recipient_dir.path(), recipient_key.clone(), lookup.clone())
                .await;
        let recipient_peer_id = recipient.endpoint().id();
        recipient.join_room(conversation).await.unwrap();

        let (row_id, expected_bytes, expected_hash) = {
            let (mut sender, _sender_handles) =
                build_runtime_for_test(sender_dir.path(), sender_key.clone(), lookup.clone()).await;
            let outcome = sender.application_commands().send_message(
                crate::application_commands::SendMessage {
                    idempotency_key: "crash-replay".into(),
                    conversation_id: conversation,
                    text: "survive restart".into(),
                    thread_target: None,
                },
            );
            let crate::application_commands::CommandOutcome::Applied(message) = outcome else {
                panic!("message admission should succeed");
            };
            let rows = sender.storage().list_outgoing_for_topic(&topic).unwrap();
            assert_eq!(rows.len(), 1);
            let bytes = rows[0].signed_bytes.clone();
            let hash = *blake3::hash(&bytes).as_bytes();
            sender.stop().await.unwrap();
            (message.event_id, bytes, hash)
        };

        let mut recipient_events = recipient.subscribe_ui_events();
        let (mut sender, _sender_handles) =
            build_runtime_for_test(sender_dir.path(), sender_key.clone(), lookup.clone()).await;
        sender
            .room_sender_session()
            .set_bootstrap_peers_for_test(vec![recipient_peer_id]);

        let rows = sender.storage().list_outgoing_for_topic(&topic).unwrap();
        assert_eq!(rows.len(), 1, "restart must not silently lose the queued row");
        assert_eq!(rows[0].event_id, row_id);
        assert_eq!(rows[0].signed_bytes, expected_bytes);
        assert_eq!(rows[0].delivery_state, "queued");

        let recorder = sender.room_sender_session().recorded_broadcasts();
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            loop {
                let has_neighbor = sender
                    .room_members()
                    .get(&topic)
                    .map(|peers| peers.contains(&recipient_peer_id))
                    .unwrap_or(false);
                let broadcast_seen =
                    recorder.lock().unwrap().iter().any(|(recorded_topic, bytes)| {
                        *recorded_topic == topic && bytes == &expected_bytes
                    });
                let recipient_row = recipient
                    .message_store()
                    .find_message_by_hash(&expected_hash)
                    .unwrap();
                if has_neighbor && broadcast_seen && recipient_row.is_some() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("restarted sender must join neighbor, replay payload, and persist on recipient");

        let mut inbound_seen = false;
        while let Ok(ev) = recipient_events.try_recv() {
            if let crate::ui_events::UiEvent::InboundMessage { payload, .. } = ev {
                if payload == "survive restart" {
                    inbound_seen = true;
                }
            }
        }
        assert!(inbound_seen, "recipient must publish InboundMessage UI event");

        // Trigger a second replay pass over live gossip to verify recipient canonical SQLite deduplication.
        sender
            .broadcast_room(conversation, expected_bytes.clone())
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;

        let recipient_messages = recipient
            .message_store()
            .get_messages_for_topic(&conversation, 10, 0)
            .unwrap();
        assert_eq!(
            recipient_messages.len(),
            1,
            "duplicate replay must not insert duplicate recipient rows"
        );
        assert_eq!(recipient_messages[0].body, "survive restart");

        let rows_after = sender.storage().list_outgoing_for_topic(&topic).unwrap();
        assert_eq!(rows_after.len(), 1);
        assert_eq!(
            rows_after[0].delivery_state, "queued",
            "room gossip has no recipient ACK, so state must remain queued/unconfirmed"
        );
        assert!(
            rows_after[0].retry_count >= 1,
            "retry loop must increment retry_count after connected-neighbor broadcast"
        );
        let sender_chat_row = sender
            .message_store()
            .find_message_by_hash(&expected_hash)
            .unwrap()
            .unwrap();
        assert_ne!(
            sender_chat_row.delivery_state, "delivered",
            "sender must never fabricate Delivered state without recipient ACK"
        );

        sender.stop().await.unwrap();
        recipient.stop().await.unwrap();
    }

    #[tokio::test]
    async fn read_receipt_emits_once_with_local_message_id() {
        use crate::{
            chat_core::{Message, SignedMessage},
            ui_events::UiEvent,
        };

        let dir = tempfile::tempdir().unwrap();
        let mut runtime = DesktopRuntime::start(dir.path())
            .await
            .expect("runtime starts");
        let conversation = [81u8; 32];
        let sender = iroh::SecretKey::generate();
        let local_user = *runtime.endpoint().id().as_bytes();
        let outgoing = SignedMessage::sign_and_encode(
            &sender,
            &Message::Message {
                text: "local outgoing".into(),
            },
        )
        .unwrap();
        let local_hash = *blake3::hash(&outgoing).as_bytes();
        let store = runtime.message_store();
        assert!(store
            .insert_chat_message(
                &local_hash,
                &conversation,
                sender.public().as_bytes(),
                1,
                "text",
                "local outgoing",
                Some(&outgoing),
                None,
                &local_user,
            )
            .unwrap());
        let local_row_id = store.find_message_by_hash(&local_hash).unwrap().unwrap().id;
        let mut events = runtime.ui_event_tx.subscribe();
        let wire_id = *blake3::hash(b"different remote id").as_bytes();
        assert_ne!(local_hash, wire_id);
        let ack = SignedMessage::sign_and_encode(
            &iroh::SecretKey::generate(),
            &Message::ReadReceipt {
                message_hash: local_hash,
            },
        )
        .unwrap();

        let room_session = runtime.room_sender_session();
        room_session
            .ingest_room_frame_for_test(conversation, &ack)
            .unwrap();
        let received = events.try_recv().expect("first ack publishes event");
        assert!(
            matches!(received, UiEvent::DeliveryStateChanged { message_id, state: crate::chat_history::DeliveryState::Seen } if message_id == local_row_id)
        );
        assert_eq!(
            store
                .find_message_by_hash(&local_hash)
                .unwrap()
                .unwrap()
                .delivery_state,
            "seen"
        );

        room_session
            .ingest_room_frame_for_test(conversation, &ack)
            .unwrap();
        assert!(matches!(
            events.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
        runtime.stop().await.unwrap();
    }

    #[tokio::test]
    async fn runtime_exposes_shared_store_read_state_and_commands() {
        let dir = tempfile::tempdir().unwrap();
        let mut runtime = DesktopRuntime::start(dir.path())
            .await
            .expect("runtime starts");
        let first = runtime.message_store();
        let second = runtime.message_store();
        let conversation = [71u8; 32];
        let message_id = [72u8; 32];
        let sender = [73u8; 32];
        let local = *runtime.endpoint().id().as_bytes();
        first
            .insert_chat_message(
                &message_id,
                &conversation,
                &sender,
                1,
                "text",
                "incoming",
                None,
                None,
                &local,
            )
            .unwrap();
        assert_eq!(
            second
                .get_conversation_meta(&conversation)
                .unwrap()
                .unwrap()
                .last_message_preview,
            "incoming"
        );
        assert_eq!(runtime.mark_read(&conversation).unwrap(), Some(1));

        let outcome =
            runtime
                .application_commands()
                .send_message(crate::application_commands::SendMessage {
                    idempotency_key: "runtime-send".into(),
                    conversation_id: conversation,
                    text: "outgoing".into(),
                    thread_target: None,
                });
        let crate::application_commands::CommandOutcome::Applied(prepared) = outcome else {
            panic!("runtime command should admit message");
        };
        assert_eq!(
            second
                .get_conversation_meta(&conversation)
                .unwrap()
                .unwrap()
                .last_message_preview,
            "outgoing"
        );
        assert_eq!(
            runtime
                .storage()
                .list_outgoing_for_topic(&crate::TopicId::from_bytes(conversation))
                .unwrap()
                .len(),
            1
        );
        assert!(!prepared.encoded.is_empty());
        runtime.stop().await.unwrap();
    }

    #[tokio::test]
    async fn read_receipt_is_idempotent_uses_local_id_and_preserves_unread_count() {
        let dir = tempfile::tempdir().unwrap();
        let mut runtime = DesktopRuntime::start(dir.path())
            .await
            .expect("runtime starts");
        let conversation = [81u8; 32];
        let sender_key = iroh::SecretKey::generate();
        let sender = *sender_key.public().as_bytes();
        let local = *runtime.endpoint().id().as_bytes();
        let signed = crate::chat_core::SignedMessage::sign_and_encode(
            &sender_key,
            &crate::chat_core::Message::Message {
                text: "receipt target".into(),
            },
        )
        .unwrap();
        let hash = *blake3::hash(&signed).as_bytes();
        let store = runtime.message_store();
        store
            .insert_chat_message(
                &hash,
                &conversation,
                &sender,
                10,
                "text",
                "receipt target",
                Some(&signed),
                None,
                &local,
            )
            .unwrap();
        let row = store.find_message_by_hash(&hash).unwrap().unwrap();
        assert!(store
            .update_message_delivery_state_monotonic(&hash, "room_published")
            .unwrap());
        let unread_before = store.total_unread_count().unwrap();
        let mut events = runtime.subscribe_ui_events();
        let receipt = crate::chat_core::Message::ReadReceiptExact {
            message_hash: hash,
            message_id: [0xabu8; 32],
        };
        let receipt_bytes =
            crate::chat_core::SignedMessage::sign_and_encode(&sender_key, &receipt).unwrap();

        assert!(!runtime
            .room_sender_session()
            .ingest_room_frame_for_test(conversation, &receipt_bytes)
            .unwrap());
        let first = events.try_recv().expect("first receipt emits an event");
        assert!(
            matches!(first, crate::ui_events::UiEvent::DeliveryStateChanged { message_id, state: crate::chat_history::DeliveryState::Seen } if message_id == row.id)
        );
        assert!(
            events.try_recv().is_err(),
            "one receipt emits exactly one delivery event"
        );
        assert_eq!(
            store
                .find_message_by_hash(&hash)
                .unwrap()
                .unwrap()
                .delivery_state,
            "seen"
        );
        assert_eq!(store.total_unread_count().unwrap(), unread_before);

        assert!(!runtime
            .room_sender_session()
            .ingest_room_frame_for_test(conversation, &receipt_bytes)
            .unwrap());
        assert!(
            events.try_recv().is_err(),
            "replaying receipt emits no additional delivery event"
        );
        assert_eq!(store.total_unread_count().unwrap(), unread_before);
        runtime.stop().await.unwrap();
    }

    /// Source audit: the config-based production startup path must build the
    /// network identity and the SQLite store exactly once, and must leave the
    /// protocol graph construction to [`DesktopRuntime::start_with`].
    ///
    /// `DesktopRuntime::start` is the pre-existing ephemeral-identity helper for
    /// headless callers and is deliberately out of scope here.
    #[test]
    fn start_from_config_is_the_single_production_construction_site() {
        const SOURCE: &str = include_str!("desktop_runtime.rs");
        let production = SOURCE
            .split_once("#[cfg(test)]")
            .map(|(before, _)| before)
            .unwrap_or(SOURCE);

        let config_path = production
            .split_once("pub async fn start_from_config(")
            .expect("start_from_config must exist")
            .1;
        let (config_body, graph) = config_path
            .split_once("pub async fn start_with(")
            .expect("start_with must follow start_from_config");
        let (graph_body, after_graph) = graph
            .split_once("fn pump_events<T>(")
            .expect("pump_events must follow start_with");
        let start_body = after_graph
            .split_once("pub async fn start(")
            .expect("start helper must follow event pump")
            .1
            .split_once("#[cfg(test)]")
            .map(|(body, _)| body)
            .unwrap_or(after_graph);

        for (path, body, expected_endpoint, expected_storage) in [
            ("start_from_config", config_body, 1, 1),
            ("start_with", graph_body, 0, 0),
            ("start", start_body, 1, 1),
        ] {
            assert_eq!(
                body.matches("Endpoint::builder(").count(),
                expected_endpoint,
                "{path} must contain exactly {expected_endpoint} Endpoint builder site(s)"
            );
            assert_eq!(
                body.matches("Storage::open(").count(),
                expected_storage,
                "{path} must contain exactly {expected_storage} Storage open site(s)"
            );
        }

        assert_eq!(
            config_body.matches("Self::start_with(parts)").count(),
            1,
            "start_from_config must delegate the protocol graph to start_with"
        );
        assert_eq!(
            graph_body.matches("Endpoint::builder(").count(),
            0,
            "start_with must not build another Endpoint"
        );
        assert_eq!(
            graph_body.matches("Storage::open(").count(),
            0,
            "start_with must not build another Storage"
        );

        // Discovery flags must reach endpoint construction rather than being
        // accepted and silently ignored by the config wrapper.
        assert!(
            config_body.contains("MdnsAddressLookup::builder()"),
            "enable_mdns must build an mDNS address lookup"
        );
        assert!(
            config_body.contains(".subscribe().await"),
            "the mDNS subscriber must be registered before bind"
        );
        assert!(
            config_body.contains("DhtAddressLookup::builder()"),
            "enable_dht must register a Mainline DHT lookup"
        );
        assert!(
            config_body.contains("AddrFilter::unfiltered()"),
            "publish_direct_addresses must select the unfiltered DHT address filter"
        );
    }
}
