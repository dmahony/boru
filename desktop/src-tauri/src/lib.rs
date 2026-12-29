pub mod bridge;
pub mod ui_preferences;
pub mod settings;
pub mod rooms;
mod list_rooms;
pub mod commands;
#[cfg(feature = "diagnostics-test")]
mod diagnostics_test;
mod page_cancel;
mod dm_trace;
pub mod persistence;
pub mod identity;
mod tunnel_ipc;

use std::{
    collections::HashMap,
    path::PathBuf,
    str::FromStr,
    sync::{Arc, Mutex},
};
use boru_core::ui_events::{EventCursor, ReplayResult, SequencedUiEvent};
use serde::Serialize;
use crate::identity::{IdentityState, StartupState};
use tauri::{Emitter, Manager, State};

const UI_EVENT: &str = "boru://ui-event";
const PEER_UPDATE_EVENT: &str = "boru://peer-update";
const DISCOVERY_EVENT: &str = "boru://discovery-update";
const PEER_PROJECTION_EVENT: &str = "boru://peer-projection";

type PeerProjectionStore = Arc<Mutex<boru_core::discovery_presence_projection::DiscoveryPresenceProjection>>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FriendRequestSummary { request_id: String, peer_id: String, direction: &'static str, message: Option<String>, created_at_unix_ms: u64 }

#[tauri::command]
async fn list_friend_requests(state: State<'_, AppState>) -> Result<Vec<FriendRequestSummary>, bridge::AppError> {
    with_runtime(state, |runtime| {
        let local = runtime.endpoint().id().to_string();
        let requests = boru_core::friend_request::FriendRequestStore::load(runtime.data_dir()).map_err(db_error)?;
        let mut rows = requests.list_incoming_by_status(&local, boru_core::friend_request::FriendRequestStatus::Pending).into_iter().map(|r| FriendRequestSummary { request_id: r.id.clone(), peer_id: r.requester.clone(), direction: "incoming", message: r.message.clone(), created_at_unix_ms: r.created_at_unix_ms }).collect::<Vec<_>>();
        rows.extend(requests.list_outgoing_by_status(&local, boru_core::friend_request::FriendRequestStatus::Pending).into_iter().map(|r| FriendRequestSummary { request_id: r.id.clone(), peer_id: r.recipient.clone(), direction: "outgoing", message: r.message.clone(), created_at_unix_ms: r.created_at_unix_ms }));
        Ok(rows)
    }).await
}

#[tauri::command]
fn list_peer_projections(state: State<'_, AppState>) -> Result<Vec<boru_core::discovery_presence_projection::PeerProjection>, String> {
    state.peer_projections.lock().map(|p| p.list()).map_err(|_| "peer projection lock poisoned".to_owned())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PeerProfileResponse { peer_id: String, relationship: String, projection: Option<boru_core::discovery_presence_projection::PeerProjection> }
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct PeerCommandRequest { peer_id: String }

fn authorize_direct_message(relationship: boru_core::friends::FriendRelationship) -> Result<(), bridge::AppError> {
    if relationship == boru_core::friends::FriendRelationship::Friends {
        Ok(())
    } else {
        Err(bridge::AppError::Conflict)
    }
}

fn accepted_direct_peers(runtime: &DesktopRuntime) -> Result<Vec<iroh::PublicKey>, bridge::AppError> {
    let value = runtime.storage().kv_get("friends").map_err(db_error)?;
    let friends = match value {
        Some(value) => serde_json::from_str::<boru_core::friends::FriendsStore>(&value)
            .map_err(|error| bridge::AppError::Db(format!("invalid friends store: {error}")))?,
        None => boru_core::friends::FriendsStore::empty_at(runtime.data_dir()),
    };
    let mut peers = friends.iter()
        .filter(|(_, record)| record.relationship == boru_core::friends::FriendRelationship::Friends)
        .filter_map(|(id, _)| iroh::PublicKey::from_str(id.as_str()).ok())
        .filter(|peer| peer.as_bytes() != runtime.endpoint().id().as_bytes())
        .collect::<Vec<_>>();
    peers.sort_by_key(|peer| peer.to_string());
    Ok(peers)
}

fn restore_accepted_direct_conversations(runtime: &DesktopRuntime) -> Result<(), bridge::AppError> {
    let local = iroh::PublicKey::from_bytes(runtime.endpoint().id().as_bytes())
        .expect("endpoint identity is a public key");
    let peers = accepted_direct_peers(runtime)?;
    crate::dm_trace::record(
        "accepted_peers_projection",
        if peers.is_empty() { "empty" } else { "nonempty" },
    );
    let mut conversations = runtime.conversations();
    let mut changed = Vec::new();
    for peer in &peers {
        let topic = boru_core::contact::direct_topic(&local, peer);
        if conversations.find(&topic).is_none() {
            conversations.upsert(boru_core::conversations::ConversationEntry::new(
                topic, peer.to_string(), peer.to_string(),
            ));
            changed.push(topic);
            crate::dm_trace::record("conversation_upsert", "created");
        } else {
            crate::dm_trace::record("conversation_upsert", "existing");
        }
    }
    if !changed.is_empty() {
        let saved = conversations.save_to_sqlite(runtime.storage());
        crate::dm_trace::record(
            "conversation_persist",
            if saved.is_ok() { "ok" } else { "error" },
        );
        saved.map_err(db_error)?;
    }
    drop(conversations);
    for topic in changed {
        let _ = runtime.publish_ui_event(boru_core::ui_events::UiEvent::ConversationChanged {
            conversation_id: *topic.as_bytes(),
        });
    }
    let session = runtime.room_sender_session();
    tauri::async_runtime::block_on(async {
        for peer in peers {
            let topic = boru_core::contact::direct_topic(&local, &peer);
            crate::dm_trace::record("accepted_conversation_join", "started");
            let joined = session.join_with_bootstrap(*topic.as_bytes(), vec![peer]).await;
            crate::dm_trace::record(
                "accepted_conversation_join",
                if joined.is_ok() { "ok" } else { "error" },
            );
            joined.map_err(db_error)?;
        }
        Ok::<_, bridge::AppError>(())
    })
}

fn reconcile_runtime_event(
    runtime: &DesktopRuntime,
    event: &boru_core::ui_events::UiEvent,
) -> Result<(), bridge::AppError> {
    if matches!(event, boru_core::ui_events::UiEvent::FriendsListChanged) {
        crate::dm_trace::record("friends_event_reconcile", "started");
        let reconciled = restore_accepted_direct_conversations(runtime);
        crate::dm_trace::record(
            "friends_event_reconcile",
            if reconciled.is_ok() { "ok" } else { "error" },
        );
        reconciled?;
    }
    Ok(())
}

pub(crate) struct RuntimeEventReceivers {
    ui_events: tokio::sync::broadcast::Receiver<SequencedUiEvent>,
    peer_updates: tokio::sync::broadcast::Receiver<boru_core::desktop_runtime::PeerUpdate>,
    discovery_updates: Option<tokio::sync::broadcast::Receiver<boru_core::discovery_service::PeerUpdate>>,
}

pub(crate) fn subscribe_runtime_event_receivers(runtime: &DesktopRuntime) -> RuntimeEventReceivers {
    RuntimeEventReceivers {
        ui_events: runtime.subscribe_sequenced_ui_events(),
        peer_updates: runtime.subscribe_peer_updates(),
        discovery_updates: runtime.subscribe_discovery_updates(),
    }
}

pub(crate) fn spawn_runtime_event_forwarders<R: tauri::Runtime>(
    handle: tauri::AppHandle<R>,
    receivers: RuntimeEventReceivers,
) -> Vec<tauri::async_runtime::JoinHandle<()>> {
    let RuntimeEventReceivers {
        mut ui_events,
        mut peer_updates,
        discovery_updates,
    } = receivers;
    let mut tasks = Vec::with_capacity(3);
    let peer_handle = handle.clone();
    let projection_store = handle.state::<AppState>().peer_projections.clone();
    tasks.push(tauri::async_runtime::spawn(async move {
        loop {
            match peer_updates.recv().await {
                Ok(update) => {
                    let peer_id = update.peer_id.to_string();
                    let now_ms = update.last_seen;
                    if let Ok(mut projections) = projection_store.lock() {
                        if let Ok(snapshot) = projections.connectivity_update(
                            &peer_id,
                            update.status == boru_core::desktop_runtime::PeerStatus::Online,
                            now_ms,
                        ) {
                            let _ = peer_handle.emit(PEER_PROJECTION_EVENT, snapshot);
                        }
                    }
                    let _ = peer_handle.emit(PEER_UPDATE_EVENT, update);
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    }));
    if let Some(mut discovery_updates) = discovery_updates {
        let discovery_handle = handle.clone();
        let discovery_store = handle.state::<AppState>().peer_projections.clone();
        tasks.push(tauri::async_runtime::spawn(async move {
            loop {
                match discovery_updates.recv().await {
                    Ok(update) => {
                        use boru_core::discovery_presence_projection::DiscoveryEvent;
                        use boru_core::discovery_service::PeerUpdate as RuntimeDiscoveryUpdate;
                        let event = match update {
                            RuntimeDiscoveryUpdate::Seen { node_id, source } => {
                                let source = boru_core::discovery_presence_projection::discovery_source(source);
                                let peer_id = node_id.to_string();
                                if let Ok(mut projections) = discovery_store.lock() {
                                    let _ = projections.discovered(&peer_id, source.clone(), unix_ms());
                                }
                                DiscoveryEvent::Seen { node_id: peer_id, source }
                            }
                            RuntimeDiscoveryUpdate::Advertised { node_id, advertised } => {
                                DiscoveryEvent::Advertised {
                                    node_id: node_id.to_string(),
                                    advertised: advertised.to_string(),
                                }
                            }
                            RuntimeDiscoveryUpdate::Expired { node_id } => {
                                DiscoveryEvent::Expired { node_id: node_id.to_string() }
                            }
                        };
                        let _ = discovery_handle.emit(DISCOVERY_EVENT, event);
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }));
    }
    tasks.push(tauri::async_runtime::spawn(async move {
        loop {
            match ui_events.recv().await {
                Ok(event) => {
                    if matches!(&event.event, boru_core::ui_events::UiEvent::FriendsListChanged) {
                        crate::dm_trace::record("tauri_friends_event", "received");
                        let runtime_state = handle.state::<AppState>().runtime.clone();
                        let reconcile_result = tauri::async_runtime::spawn_blocking(move || {
                            let guard = runtime_state.lock().map_err(db_error)?;
                            let runtime = guard
                                .as_ref()
                                .ok_or_else(|| bridge::AppError::Internal("runtime unavailable".into()))?;
                            reconcile_runtime_event(runtime, &boru_core::ui_events::UiEvent::FriendsListChanged)
                        })
                        .await;
                        match reconcile_result {
                            Ok(Ok(())) => crate::dm_trace::record("tauri_friends_reconcile", "ok"),
                            _ => {
                                crate::dm_trace::record("tauri_friends_reconcile", "error");
                                eprintln!("Boru: failed to restore accepted direct conversations after friend update");
                            }
                        }
                    }
                    let _ = handle.emit(UI_EVENT, envelope(&event));
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let _ = handle.emit("boru://resnapshot-required", ());
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    }));
    tasks
}

fn resolve_peer_command(runtime: &DesktopRuntime, peer_id: &str) -> Result<(iroh::PublicKey, boru_core::friends::FriendRelationship), bridge::AppError> {
    let peer = iroh::PublicKey::from_str(peer_id).map_err(|_| bridge::AppError::InvalidParam { field: "peer_id".into(), reason: "invalid public key".into() })?;
    if peer.as_bytes() == runtime.endpoint().id().as_bytes() { return Err(bridge::AppError::InvalidParam { field: "peer_id".into(), reason: "cannot target the local identity".into() }); }
    // Do not use FriendsStore::load_from_sqlite here: its recovery behavior
    // intentionally falls back to an empty store, which is unsafe for an
    // authorization decision. Missing data means no relationship; read/parse
    // errors must fail closed as a typed database error.
    let value = runtime.storage().kv_get("friends").map_err(db_error)?;
    let friends = match value {
        Some(value) => serde_json::from_str::<boru_core::friends::FriendsStore>(&value)
            .map_err(|error| bridge::AppError::Db(format!("invalid friends store: {error}")))?,
        None => boru_core::friends::FriendsStore::empty_at(runtime.data_dir()),
    };
    let id = boru_core::friends::FriendId::from_public_key(peer);
    let relationship = friends.get(&id).map(|r| r.relationship).unwrap_or_default();
    if relationship == boru_core::friends::FriendRelationship::Blocked { return Err(bridge::AppError::Conflict); }
    Ok((peer, relationship))
}

#[tauri::command]
async fn get_peer_profile(state: State<'_, AppState>, request: PeerCommandRequest) -> Result<PeerProfileResponse, bridge::AppError> {
    let projections = state.peer_projections.clone();
    with_runtime(state, move |runtime| {
        let (peer, relationship) = resolve_peer_command(runtime, &request.peer_id)?;
        let projection = projections.lock().map_err(db_error)?.get(&peer.to_string());
        Ok(PeerProfileResponse { peer_id: peer.to_string(), relationship: format!("{relationship:?}").to_lowercase(), projection })
    }).await
}

#[tauri::command]
async fn start_direct_message(state: State<'_, AppState>, request: PeerCommandRequest) -> Result<String, bridge::AppError> {
    with_runtime(state, move |runtime| {
        let (peer, relationship) = resolve_peer_command(runtime, &request.peer_id)?;
        authorize_direct_message(relationship)?;
        let topic = boru_core::contact::direct_topic(&iroh::PublicKey::from_bytes(runtime.endpoint().id().as_bytes()).expect("endpoint identity is a public key"), &peer);
        let mut conversations = runtime.conversations();
        if conversations.find(&topic).is_none() {
            conversations.upsert(boru_core::conversations::ConversationEntry::new(topic, peer.to_string(), peer.to_string()));
            conversations.save_to_sqlite(runtime.storage()).map_err(db_error)?;
        }
        Ok(topic.to_string())
    }).await
}

#[derive(Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct UiEventEnvelope {
    epoch: String,
    revision: u64,
    event_id: String,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum ReplayDto {
    Events { events: Vec<UiEventEnvelope> },
    Resnapshot { current_revision: u64 },
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CursorDto {
    epoch: String,
    revision: u64,
}

fn envelope(event: &SequencedUiEvent) -> UiEventEnvelope {
    let (epoch, _) = event.event_id.rsplit_once(':').unwrap_or_default();
    UiEventEnvelope {
        epoch: epoch.to_owned(),
        revision: event.revision,
        event_id: event.event_id.clone(),
    }
}

use boru_core::{
    desktop_runtime::{DesktopRuntime, DesktopRuntimeConfig},
    snapshot::{
        AppSnapshot, ContactDto, ContactStatusDto, NetworkHealthSnapshot, RoomSnapshot,
        SNAPSHOT_SCHEMA_VERSION,
    },
};


#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotResponse {
    snapshot: AppSnapshot,
    cursor: UiEventEnvelope,
}

#[tauri::command]
async fn get_app_snapshot(state: State<'_, AppState>) -> Result<SnapshotResponse, String> {
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(|_| "runtime state lock poisoned".to_owned())?;
        let runtime = guard.as_ref().ok_or_else(|| "runtime unavailable".to_owned())?;
        let (snapshot, cursor) = runtime.get_app_snapshot_with_revision();
        Ok(SnapshotResponse { snapshot, cursor: UiEventEnvelope { epoch: cursor.epoch, revision: cursor.revision, event_id: String::new() } })
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn replay_ui_events(state: State<'_, AppState>, cursor: CursorDto) -> Result<ReplayDto, String> {
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(|_| "runtime state lock poisoned".to_owned())?;
        let runtime = guard.as_ref().ok_or_else(|| "runtime unavailable".to_owned())?;
        let cursor = EventCursor { epoch: cursor.epoch, revision: cursor.revision };
        Ok(match runtime.replay_ui_events_from(&cursor) {
            ReplayResult::Events(events) => ReplayDto::Events { events: events.iter().map(envelope).collect() },
            ReplayResult::Resnapshot { current_revision } => ReplayDto::Resnapshot { current_revision },
        })
    }).await.map_err(|e| e.to_string())?
}

/// Shared state for read-only desktop bridge commands.
pub struct AppState {
    runtime: Arc<Mutex<Option<DesktopRuntime>>>,
    peer_projections: PeerProjectionStore,
    pub(crate) tunnel_service: Arc<Mutex<Option<Arc<boru_core::tunnel::service::TunnelService>>>>,
    pub(crate) whisper_handle: Arc<Mutex<Option<boru_core::whisper::WhisperHandle>>>,
    pub(crate) whisper_events_rx: Arc<Mutex<Option<Arc<tokio::sync::Mutex<tokio::sync::mpsc::Receiver<boru_core::whisper::WhisperEvent>>>>>>,
    pub(crate) runtime_handles: Arc<Mutex<Option<boru_core::desktop_runtime::DesktopRuntimeHandles>>>,
    page_requests: Arc<Mutex<HashMap<String, page_cancel::RequestCancel>>>,
    sent_command_ids: Arc<Mutex<std::collections::HashSet<String>>>,
    data_dir: Arc<Mutex<Option<PathBuf>>>,
}

#[cfg(test)]
mod test_fixture;
#[cfg(test)]
mod tests;

macro_rules! app_command_handler {
    ($($runtime_only:path),* $(,)?) => {
        tauri::generate_handler![
            get_bootstrap,
            list_conversations,
            get_messages_page,
            cancel_messages_page,
            list_friend_requests,
            get_contacts,
            get_network_status,
            get_settings,
            update_settings,
            ui_preferences::load_ui_preferences,
            ui_preferences::save_ui_preferences,
            get_app_snapshot,
            replay_ui_events,
            list_peer_projections,
            get_peer_profile,
            start_direct_message,
            tunnel_ipc::tunnel_list, tunnel_ipc::scan_local_services, tunnel_ipc::revoke_tunnel,
            list_rooms,
            send_message,
            mark_read,
            commands::open_room::open_room,
            friend_request,
            accept_friend_request,
            decline_friend_request,
            block_friend,
            accept_invitation,
            create_peer_invitation,
            identity::get_startup_state,
            identity::list_profiles,
            identity::select_identity,
            identity::create_identity,
            identity::update_alias,
            $($runtime_only,)*
            #[cfg(feature = "diagnostics-test")]
            diagnostics_test::test_diagnostics_ping
        ]
    };
}

#[cfg(test)]
fn command_handler<R: tauri::Runtime>() -> impl Fn(tauri::ipc::Invoke<R>) -> bool {
    app_command_handler!()
}

fn production_command_handler() -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool {
    app_command_handler![
        media_begin_upload,
        media_write_chunk,
        media_finish_upload,
        media_read_chunk,
        media_cancel,
    ]
}

fn db_error(error: impl std::fmt::Display) -> bridge::AppError {
    bridge::AppError::Db(error.to_string())
}

struct PageRequestGuard {
    requests: Arc<Mutex<HashMap<String, page_cancel::RequestCancel>>>,
    id: String,
}

impl Drop for PageRequestGuard {
    fn drop(&mut self) {
        if let Ok(mut requests) = self.requests.lock() {
            requests.remove(&self.id);
        }
    }
}

/// Run `read` against the managed runtime on the blocking pool.
///
/// Kept separate from the command functions so the command bodies can be
/// exercised from unit tests, where `tauri::State` cannot be constructed.
async fn with_runtime<T, F>(state: State<'_, AppState>, read: F) -> Result<T, bridge::AppError>
where
    F: FnOnce(&DesktopRuntime) -> Result<T, bridge::AppError> + Send + 'static,
    T: Send + 'static,
{
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(db_error)?;
        let runtime = guard
            .as_ref()
            .ok_or_else(|| bridge::AppError::Internal("runtime unavailable".into()))?;
        read(runtime)
    })
    .await
    .map_err(db_error)?
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendMessageRequest { idempotency_key: String, conversation_id: Vec<u8>, text: String, thread_target: Option<boru_core::threads::ThreadTarget> }
#[derive(serde::Deserialize)]
struct SendMessageArgs { request: SendMessageRequest }
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SendMessageResponse { event_id: u64, message_hash: String }
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct MarkReadRequest { conversation_id: Vec<u8> }

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct FriendRequestArgs { peer_id: String, message: Option<String> }
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct FriendRequestIdArgs { request_id: String }
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AcceptInvitationArgs { invitation: String }

#[tauri::command]
async fn create_peer_invitation(state: State<'_, AppState>) -> Result<String, bridge::AppError> {
    with_runtime(state, |runtime| {
        let peer_id = iroh::PublicKey::from_bytes(runtime.endpoint().id().as_bytes())
            .map_err(db_error)?;
        let display_name = runtime.storage().kv_get("identity_alias_v1")
            .map_err(db_error)?
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "Boru peer".to_owned());
        boru_core::peer_invitation::PeerInvitation::builder()
            .peer_id(peer_id)
            .display_name(&display_name)
            .build()
            .to_uri()
            .map_err(db_error)
    }).await
}

/// Response for [`accept_invitation`].
///
/// `persisted` reports that the resulting relationship/request state is
/// durably recorded in SQLite, and is decided before any transport attempt;
/// `delivery` reports what whisper did afterwards. A failed delivery therefore
/// still carries `persisted: true` — the request is durably recorded and must
/// not be presented to the user as if it was lost.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InvitationResponse {
    peer_id: String,
    request_id: Option<String>,
    outcome: &'static str,
    persisted: bool,
    delivery: &'static str,
    transport_error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FriendRequestResponse {
    request_id: String,
    peer_id: String,
    persisted: bool,
    delivery: &'static str,
    transport_error: Option<String>,
}

struct PreparedFriendRequestAcceptance {
    request_id: String,
    peer: iroh::PublicKey,
    signed_payload: Vec<u8>,
}

fn prepare_friend_request_acceptance(
    runtime: &DesktopRuntime,
    request_id: &str,
) -> Result<PreparedFriendRequestAcceptance, bridge::AppError> {
    let local = runtime.endpoint().id().to_string();
    let mut friends = boru_core::friends::FriendsStore::try_load_from_sqlite(
        runtime.storage(),
        runtime.data_dir(),
    )
    .map_err(db_error)?;
    let mut requests =
        boru_core::friend_request::FriendRequestStore::load(runtime.data_dir()).map_err(db_error)?;
    let request = requests
        .get(request_id)
        .ok_or_else(|| bridge::AppError::InvalidState("friend request does not exist".into()))?;
    let peer = iroh::PublicKey::from_str(&request.requester).map_err(|_| {
        bridge::AppError::InvalidIdentity("friend request has an invalid requester identity".into())
    })?;
    if friends
        .get(&boru_core::friends::FriendId::from_public_key(peer))
        .is_some_and(|friend| {
            friend.relationship == boru_core::friends::FriendRelationship::Blocked
        })
    {
        return Err(bridge::AppError::BlockedPeer);
    }

    let signed_payload = boru_core::contact::SignedContactMessage::sign(
        runtime.endpoint().secret_key(),
        &boru_core::contact::ContactAction::FriendRequestAccepted,
    )
    .map_err(db_error)?;
    let mut transitions = boru_core::relationship_transitions::RelationshipTransitions::new(
        runtime.storage(),
        &mut friends,
        &mut requests,
        local.clone(),
    );
    transitions
        .accept(request_id, &local)
        .map_err(|error| {
            let message = error.to_string();
            if message.contains("blocked") {
                bridge::AppError::BlockedPeer
            } else {
                bridge::AppError::InvalidState(message)
            }
        })?;

    Ok(PreparedFriendRequestAcceptance {
        request_id: request_id.to_owned(),
        peer,
        signed_payload,
    })
}

fn relationship_command(state: State<'_, AppState>, operation: &'static str, peer: String, request_id: Option<String>, message: Option<String>) -> impl std::future::Future<Output=Result<String, bridge::AppError>> + Send + 'static {
    let runtime = state.runtime.clone();
    async move {
        tauri::async_runtime::spawn_blocking(move || {
            let guard = runtime.lock().map_err(db_error)?;
            let runtime = guard.as_ref().ok_or_else(|| bridge::AppError::Internal("runtime unavailable".into()))?;
            let local = runtime.endpoint().id().to_string();
            let target = if operation == "accept" || operation == "decline" { None } else {
                let parsed = iroh::EndpointId::from_str(&peer).map_err(|_| bridge::AppError::InvalidIdentity("peerId is not a valid endpoint identity".into()))?;
                let target = parsed.to_string();
                if target == local { return Err(bridge::AppError::InvalidIdentity("cannot target local identity".into())); }
                Some(target)
            };
            let mut friends = boru_core::friends::FriendsStore::try_load_from_sqlite(
                runtime.storage(),
                runtime.data_dir(),
            )
            .map_err(db_error)?;
            if target.as_ref().is_some_and(|target| friends.get(&boru_core::friends::FriendId::new(target)).is_some_and(|f| f.relationship == boru_core::friends::FriendRelationship::Blocked)) {
                return Err(bridge::AppError::BlockedPeer);
            }
            let mut requests = boru_core::friend_request::FriendRequestStore::load(runtime.data_dir()).map_err(db_error)?;
            if let Some(request_id) = request_id.as_deref() {
                let request = requests.get(request_id).ok_or_else(|| bridge::AppError::InvalidState("friend request does not exist".into()))?;
                if friends.get(&boru_core::friends::FriendId::new(&request.requester)).is_some_and(|friend| friend.relationship == boru_core::friends::FriendRelationship::Blocked) {
                    return Err(bridge::AppError::BlockedPeer);
                }
            }
            let mut transitions = boru_core::relationship_transitions::RelationshipTransitions::new(runtime.storage(), &mut friends, &mut requests, local.clone());
            let result = match operation {
                "request" => transitions.create(&local, target.as_deref().unwrap(), message).map(|(r,_)|r.id),
                "accept" => transitions.accept(request_id.as_deref().unwrap_or_default(), &local).map(|_| request_id.unwrap_or_default()),
                "decline" => transitions.decline(request_id.as_deref().unwrap_or_default(), &local).map(|_| request_id.unwrap_or_default()),
                "block" => transitions.block(target.as_deref().unwrap(), &local).map(|_| target.unwrap()),
                _ => unreachable!(),
            };
            result.map_err(|error| {
                let message = error.to_string();
                if message.contains("blocked") { bridge::AppError::BlockedPeer }
                else { bridge::AppError::InvalidState(message) }
            })
        }).await.map_err(db_error)?
    }
}

#[tauri::command]
async fn friend_request(state: State<'_, AppState>, args: FriendRequestArgs) -> Result<String, bridge::AppError> { relationship_command(state, "request", args.peer_id, None, args.message).await }
#[tauri::command]
async fn accept_friend_request(state: State<'_, AppState>, args: FriendRequestIdArgs) -> Result<FriendRequestResponse, bridge::AppError> {
    crate::dm_trace::record("accept_command", "entered");
    let runtime = state.runtime.clone();
    let prepared = tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(db_error)?;
        let runtime = guard
            .as_ref()
            .ok_or_else(|| bridge::AppError::Internal("runtime unavailable".into()))?;
        prepare_friend_request_acceptance(runtime, &args.request_id)
    })
    .await
    .map_err(db_error)??;

    let subscription = {
        let runtime = state.runtime.clone();
        let peer = prepared.peer;
        tauri::async_runtime::spawn_blocking(move || {
            let guard = runtime.lock().map_err(db_error)?;
            let runtime = guard.as_ref().ok_or_else(|| bridge::AppError::Internal("runtime unavailable".into()))?;
            let (authorized_peer, relationship) = resolve_peer_command(runtime, &peer.to_string())?;
            authorize_direct_message(relationship)?;
            let local = iroh::PublicKey::from_bytes(runtime.endpoint().id().as_bytes()).expect("endpoint identity is a public key");
            let topic = boru_core::contact::direct_topic(&local, &authorized_peer);
            let mut conversations = runtime.conversations();
            if conversations.find(&topic).is_none() {
                conversations.upsert(boru_core::conversations::ConversationEntry::new(topic, authorized_peer.to_string(), authorized_peer.to_string()));
                conversations.save_to_sqlite(runtime.storage()).map_err(db_error)?;
                let _ = runtime.publish_ui_event(boru_core::ui_events::UiEvent::ConversationChanged { conversation_id: *topic.as_bytes() });
            }
            Ok::<_, bridge::AppError>((runtime.room_sender_session(), topic, authorized_peer))
        }).await.map_err(db_error)?
    };
    let (session, topic, peer) = subscription?;
    crate::dm_trace::record("accept_command_join", "started");
    let joined = session.join_with_bootstrap(*topic.as_bytes(), vec![peer]).await;
    crate::dm_trace::record(
        "accept_command_join",
        if joined.is_ok() { "ok" } else { "error" },
    );
    joined.map_err(db_error)?;

    let durable = FriendRequestResponse {
        request_id: prepared.request_id,
        peer_id: prepared.peer.to_string(),
        persisted: true,
        delivery: "failed",
        transport_error: None,
    };
    let handle = match state.whisper_handle.lock() {
        Ok(guard) => guard.clone(),
        Err(_) => {
            return Ok(FriendRequestResponse {
                transport_error: Some("whisper transport state lock poisoned".into()),
                ..durable
            });
        }
    };
    let Some(handle) = handle else {
        return Ok(FriendRequestResponse {
            transport_error: Some("whisper transport unavailable".into()),
            ..durable
        });
    };
    match handle
        .send_control(prepared.peer, prepared.signed_payload.into())
        .await
    {
        Ok(()) => {
            crate::dm_trace::record("accept_command_control_send", "ok");
            Ok(FriendRequestResponse {
                delivery: "sent",
                ..durable
            })
        }
        Err(error) => {
            crate::dm_trace::record("accept_command_control_send", "error");
            Ok(FriendRequestResponse {
                transport_error: Some(error.to_string()),
                ..durable
            })
        }
    }
}
#[tauri::command]
async fn decline_friend_request(state: State<'_, AppState>, args: FriendRequestIdArgs) -> Result<FriendRequestResponse, bridge::AppError> {
    let runtime = state.runtime.clone();
    let prepared = tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(db_error)?;
        let runtime = guard
            .as_ref()
            .ok_or_else(|| bridge::AppError::Internal("runtime unavailable".into()))?;
        let local = runtime.endpoint().id().to_string();
        let mut friends = boru_core::friends::FriendsStore::try_load_from_sqlite(
            runtime.storage(),
            runtime.data_dir(),
        )
        .map_err(db_error)?;
        let mut requests =
            boru_core::friend_request::FriendRequestStore::load(runtime.data_dir()).map_err(db_error)?;
        let request = requests
            .get(&args.request_id)
            .ok_or_else(|| bridge::AppError::InvalidState("friend request does not exist".into()))?;
        let peer = iroh::PublicKey::from_str(&request.requester).map_err(|_| {
            bridge::AppError::InvalidIdentity("friend request has an invalid requester identity".into())
        })?;
        if friends
            .get(&boru_core::friends::FriendId::from_public_key(peer))
            .is_some_and(|friend| friend.relationship == boru_core::friends::FriendRelationship::Blocked)
        {
            return Err(bridge::AppError::BlockedPeer);
        }
        let signed_payload = boru_core::contact::SignedContactMessage::sign(
            runtime.endpoint().secret_key(),
            &boru_core::contact::ContactAction::FriendRequestRejected,
        )
        .map_err(db_error)?;
        let mut transitions = boru_core::relationship_transitions::RelationshipTransitions::new(
            runtime.storage(), &mut friends, &mut requests, local.clone(),
        );
        transitions.decline(&args.request_id, &local).map_err(|error| {
            bridge::AppError::InvalidState(error.to_string())
        })?;
        Ok::<_, bridge::AppError>(PreparedFriendRequestAcceptance {
            request_id: args.request_id,
            peer,
            signed_payload,
        })
    })
    .await
    .map_err(db_error)??;

    let durable = FriendRequestResponse {
        request_id: prepared.request_id,
        peer_id: prepared.peer.to_string(),
        persisted: true,
        delivery: "failed",
        transport_error: None,
    };
    let handle = state.whisper_handle.lock().map_err(db_error)?.clone();
    let Some(handle) = handle else {
        return Ok(FriendRequestResponse {
            transport_error: Some("whisper transport unavailable".into()),
            ..durable
        });
    };
    match handle.send_control(prepared.peer, prepared.signed_payload.into()).await {
        Ok(()) => Ok(FriendRequestResponse { delivery: "sent", ..durable }),
        Err(error) => Ok(FriendRequestResponse {
            transport_error: Some(error.to_string()),
            ..durable
        }),
    }
}
#[tauri::command]
async fn block_friend(state: State<'_, AppState>, args: FriendRequestArgs) -> Result<String, bridge::AppError> { relationship_command(state, "block", args.peer_id, None, None).await }

/// Parse an out-of-band `PeerInvitation` URI and prepare a durable outbound
/// friend request with the identity this runtime selected and started.
///
/// Ordering is the contract: the pending request, the peer's relationship
/// record, and the exact signed `ContactAction::FriendRequest` bytes are
/// committed to SQLite in one transaction *before* whisper is touched. The
/// signing key is taken from the running endpoint, so a caller can never
/// supply a local identity or key. A transport failure is reported in the
/// response (`persisted: true`, `delivery: "failed"`) instead of as an error
/// envelope, because the request itself is durably stored.
#[tauri::command]
async fn accept_invitation(state: State<'_, AppState>, args: AcceptInvitationArgs) -> Result<InvitationResponse, bridge::AppError> {
    let raw = args.invitation.trim();
    let invitation = boru_core::peer_invitation::PeerInvitation::from_uri(raw)
        .or_else(|| boru_core::peer_invitation::PeerInvitation::decode(raw).ok())
        .ok_or_else(|| bridge::AppError::InvalidParam { field: "invitation".into(), reason: "not a valid boru-chat peer invitation".into() })?;
    let runtime = state.runtime.clone();
    let (outcome, signed) = tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(db_error)?;
        let runtime = guard.as_ref().ok_or_else(|| bridge::AppError::Internal("runtime unavailable".into()))?;
        // Bind signing to the identity the runtime was started with. The
        // secret key is read from the running endpoint, never from the caller.
        let secret_key = runtime.endpoint().secret_key().clone();
        let context = boru_core::pairing_service::PairingContext::new(
            secret_key,
            runtime.profile_snapshot().map(|profile| profile.display_name).unwrap_or_default(),
            Vec::new(),
            Vec::new(),
        );
        let mut friends = boru_core::friends::FriendsStore::try_load_from_sqlite(runtime.storage(), runtime.data_dir()).map_err(db_error)?;
        let mut requests = boru_core::friend_request::FriendRequestStore::load(runtime.data_dir()).map_err(db_error)?;
        boru_core::pairing_service::prepare_outgoing_invitation(
            &invitation,
            &context,
            runtime.storage(),
            &mut friends,
            &mut requests,
        )
        .map_err(invitation_error)
    }).await.map_err(db_error)??;

    let peer = outcome.peer();
    let request_id = match &outcome {
        boru_core::pairing_service::PairingOutcome::RequestSent { request, .. }
        | boru_core::pairing_service::PairingOutcome::PendingConnection { request, .. }
        | boru_core::pairing_service::PairingOutcome::ExistingOutgoingRequest { request, .. }
        | boru_core::pairing_service::PairingOutcome::ExistingIncomingRequest { request, .. } => Some(request.id.clone()),
        _ => None,
    };
    let outcome_name = match outcome {
        boru_core::pairing_service::PairingOutcome::RequestSent { .. } => "requestSent",
        boru_core::pairing_service::PairingOutcome::AlreadyFriends { .. } => "alreadyFriends",
        boru_core::pairing_service::PairingOutcome::ExistingOutgoingRequest { .. } => "existingOutgoingRequest",
        boru_core::pairing_service::PairingOutcome::ExistingIncomingRequest { .. } => "existingIncomingRequest",
        boru_core::pairing_service::PairingOutcome::Connected { .. } => "connected",
        boru_core::pairing_service::PairingOutcome::PendingConnection { .. } => "pendingConnection",
    };
    let durable = InvitationResponse {
        peer_id: peer.to_string(),
        request_id,
        outcome: outcome_name,
        persisted: true,
        delivery: "notRequired",
        transport_error: None,
    };
    let Some(payload) = signed else {
        // Idempotent outcome: the request was already durable, nothing new to send.
        return Ok(durable);
    };
    let handle = state.whisper_handle.lock().map_err(db_error)?.clone();
    let Some(handle) = handle else {
        return Ok(InvitationResponse { delivery: "failed", transport_error: Some("whisper transport unavailable".into()), ..durable });
    };
    match handle.send_control(peer, payload.into()).await {
        Ok(()) => Ok(InvitationResponse { delivery: "sent", ..durable }),
        Err(error) => Ok(InvitationResponse { delivery: "failed", transport_error: Some(error.to_string()), ..durable }),
    }
}

/// Map the outbound-invitation preparation error to the typed IPC envelope.
fn invitation_error(error: impl std::fmt::Display) -> bridge::AppError {
    let message = error.to_string();
    if message.contains("blocked") {
        bridge::AppError::BlockedPeer
    } else if message.contains("invitation validation failed") {
        bridge::AppError::InvalidParam { field: "invitation".into(), reason: message }
    } else {
        bridge::AppError::InvalidState(message)
    }
}

#[tauri::command]
async fn send_message(state: State<'_, AppState>, args: SendMessageArgs) -> Result<SendMessageResponse, bridge::AppError> {
    let request = args.request;
    if request.idempotency_key.trim().is_empty() { return Err(bridge::AppError::InvalidParam { field: "idempotency_key".into(), reason: "must not be empty".into() }); }
    if request.text.trim().is_empty() { return Err(bridge::AppError::InvalidParam { field: "text".into(), reason: "must not be empty".into() }); }
    let conversation_id: [u8; 32] = request.conversation_id.try_into().map_err(|_| bridge::AppError::InvalidParam { field: "conversation_id".into(), reason: "must contain exactly 32 bytes".into() })?;
    let key = request.idempotency_key;
    // Reserve the key before any durable or transport work so a replayed key can
    // never reach the network. The reservation is released on failure below.
    {
        let mut sent = state.sent_command_ids.lock().map_err(db_error)?;
        if !sent.insert(key.clone()) { return Err(bridge::AppError::Conflict); }
    }
    let release_key = || {
        if let Ok(mut sent) = state.sent_command_ids.lock() { sent.remove(&key); }
    };
    let runtime = state.runtime.clone();
    let admit_key = key.clone();
    let admitted = tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(db_error)?;
        let runtime = guard.as_ref().ok_or_else(|| bridge::AppError::Internal("runtime unavailable".into()))?;
        let topic = boru_core::proto::TopicId::from_bytes(conversation_id);
        let local_id = iroh::PublicKey::from_bytes(runtime.endpoint().id().as_bytes())
            .expect("endpoint identity is a public key");
        // Direct conversations carry the authorized friend as gossip bootstrap;
        // group rooms (and anything not in the snapshot) keep the existing rules.
        let mut bootstrap = Vec::new();
        if let Some(entry) = runtime
            .conversations()
            .find(&topic)
            .filter(|entry| entry.kind == boru_core::conversations::ConversationKind::Direct)
        {
            let (peer, relationship) = resolve_peer_command(runtime, &entry.peer_id)?;
            authorize_direct_message(relationship)?;
            if boru_core::contact::direct_topic(&local_id, &peer) != topic {
                return Err(bridge::AppError::Conflict);
            }
            bootstrap.push(peer);
        } else if !runtime.get_app_snapshot().rooms.iter().any(|room| room.id == topic.to_string()) {
            return Err(bridge::AppError::NotFound { entity: "conversation".into(), id: topic.to_string() });
        }
        let prepared = match runtime.application_commands().send_message(boru_core::application_commands::SendMessage { idempotency_key: admit_key, conversation_id, text: request.text, thread_target: request.thread_target }) {
            boru_core::application_commands::CommandOutcome::Applied(value) => value,
            boru_core::application_commands::CommandOutcome::Rejected(error) => return Err(match error.code {
                boru_core::application_commands::CommandErrorCode::InvalidInput => bridge::AppError::InvalidParam { field: "request".into(), reason: error.message.into() },
                boru_core::application_commands::CommandErrorCode::Conflict => bridge::AppError::Conflict,
                boru_core::application_commands::CommandErrorCode::Unavailable => bridge::AppError::Internal(error.message.into()),
            }),
        };
        Ok((prepared, runtime.room_sender_session(), bootstrap))
    }).await;
    let (prepared, session, bootstrap) = match admitted {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => { release_key(); return Err(error); }
        Err(error) => { release_key(); return Err(db_error(error)); }
    };
    let hash = prepared.message_hash;
    if session.broadcast_with_bootstrap(conversation_id, prepared.encoded.to_vec(), bootstrap).await.is_err() {
        release_key();
        return Err(bridge::AppError::Internal("room broadcast failed".into()));
    }
    Ok(SendMessageResponse { event_id: prepared.event_id, message_hash: hash.iter().map(|byte| format!("{byte:02x}")).collect() })
}

#[tauri::command]
async fn mark_read(state: State<'_, AppState>, request: MarkReadRequest) -> Result<u32, bridge::AppError> {
    let id: [u8; 32] = request.conversation_id.try_into().map_err(|_| bridge::AppError::InvalidParam { field: "conversation_id".into(), reason: "must contain exactly 32 bytes".into() })?;
    with_runtime(state, move |runtime| {
        runtime.mark_read(&id).map(|previous| previous.unwrap_or_default()).map_err(db_error)
    }).await
}

/// Bootstrap snapshot projection used by the `get_bootstrap` command.
pub(crate) fn bootstrap_inner(runtime: &DesktopRuntime) -> Result<AppSnapshot, bridge::AppError> {
    Ok(runtime.get_app_snapshot())
}

/// Room list projection used by `list_conversations`.
pub(crate) fn conversations_inner(
    runtime: &DesktopRuntime,
) -> Result<Vec<RoomSnapshot>, bridge::AppError> {
    Ok(bootstrap_inner(runtime)?.rooms)
}

/// Contact list projection used by `get_contacts`.
pub(crate) fn contacts_inner(
    runtime: &DesktopRuntime,
) -> Result<Vec<ContactDto>, bridge::AppError> {
    let contacts = runtime.storage().list_contacts().map_err(db_error)?;
    let friends = runtime.friends_snapshot();
    let blocked_ids: std::collections::HashSet<String> = friends
        .iter()
        .filter(|(_, record)| record.relationship == boru_core::friends::FriendRelationship::Blocked)
        .filter_map(|(friend_id, _)| friend_id.parse_public_key().ok())
        .map(|public_key| public_key.as_bytes().iter().map(|byte| format!("{byte:02x}")).collect())
        .collect();
    let mut projected = std::collections::BTreeMap::new();
    for contact in contacts {
        let id = contact.user_id.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        if blocked_ids.contains(&id) {
            continue;
        }
        projected.insert(id.clone(), ContactDto {
            id: id.clone(),
            display_name: id,
            status: ContactStatusDto::Accepted,
        });
    }
    for (friend_id, record) in friends.iter() {
        if record.relationship != boru_core::friends::FriendRelationship::Friends {
            continue;
        }
        let Ok(public_key) = friend_id.parse_public_key() else { continue };
        let id = public_key.as_bytes().iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        projected.entry(id.clone()).or_insert_with(|| ContactDto {
            id: id.clone(),
            display_name: record.label.clone().unwrap_or(id),
            status: ContactStatusDto::Accepted,
        });
    }
    Ok(projected.into_values().collect())
}

/// Network status projection used by `get_network_status`.
pub(crate) fn network_status_inner(
    runtime: &DesktopRuntime,
) -> Result<NetworkHealthSnapshot, bridge::AppError> {
    bootstrap_inner(runtime)?
        .network_health
        .ok_or_else(|| bridge::AppError::Internal("network status unavailable".into()))
}

/// Settings projection used by `get_settings`.
pub(crate) fn settings_inner(
    runtime: &DesktopRuntime,
) -> Result<bridge::SettingsSummary, bridge::AppError> {
    let theme = runtime
        .storage()
        .kv_get_read_only("theme")
        .map_err(db_error)?;
    let raw_preferences = runtime
        .storage()
        .kv_get_read_only(settings::SETTINGS_KEY)
        .map_err(db_error)?;
    let preferences = settings::DesktopPreferences::decode(raw_preferences.as_deref())
        .map_err(bridge::AppError::Internal)?;
    Ok(bridge::SettingsSummary {
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        theme,
        preferences,
    })
}

#[tauri::command]
async fn get_bootstrap(state: State<'_, AppState>) -> Result<AppSnapshot, bridge::AppError> {
    with_runtime(state, bootstrap_inner).await
}

/// Lists room summaries from the current app snapshot projection.
#[tauri::command]
async fn list_rooms(state: State<'_, AppState>) -> Result<Vec<bridge::dto::RoomSummary>, bridge::AppError> {
    with_runtime(state, |runtime| {
        list_rooms::project(runtime.get_app_snapshot(), &runtime.message_store())
    })
    .await
}

/// Lists room conversations. Direct-message threads are included by `get_bootstrap`.
#[tauri::command]
async fn list_conversations(
    state: State<'_, AppState>,
) -> Result<Vec<RoomSnapshot>, bridge::AppError> {
    with_runtime(state, conversations_inner).await
}

/// Load one newest-first history page for a conversation.
///
/// Shared by `get_messages_page` and `open_room` so that cursor handling,
/// pagination and row mapping exist exactly once.
fn load_messages_page(
    runtime: &DesktopRuntime,
    conversation_id: &str,
    cursor: Option<String>,
    limit: Option<u32>,
    _request_id: Option<String>,
) -> Result<bridge::dto::MessageHistoryPage, bridge::AppError> {
    let params = bridge::PageParams::new(limit)?;
    let cursor = cursor
        .map(|value| bridge::decode_cursor(&value))
        .transpose()?;
    let topic = boru_core::proto::TopicId::from_str(conversation_id).map_err(|_| {
        bridge::AppError::InvalidParam {
            field: "conversation_id".into(),
            reason: "must be a topic identifier".into(),
        }
    })?;
    if !runtime
        .get_app_snapshot()
        .rooms
        .iter()
        .any(|room| room.id == conversation_id)
    {
        let conversations = runtime.conversations();
        if let Some(entry) = conversations.find(&topic).filter(|entry| entry.kind == boru_core::conversations::ConversationKind::Direct) {
            let (peer, relationship) = resolve_peer_command(runtime, &entry.peer_id)?;
            authorize_direct_message(relationship)?;
            if boru_core::contact::direct_topic(&iroh::PublicKey::from_bytes(runtime.endpoint().id().as_bytes()).expect("endpoint identity is a public key"), &peer) == topic {
                // Authorized direct conversation; history is empty or comes from MessageStore.
            } else {
                return Err(bridge::AppError::Conflict);
            }
        } else {
        return Err(bridge::AppError::NotFound {
            entity: "conversation".into(),
            id: conversation_id.to_owned(),
        });
        }
    }
    let before = cursor
        .map(|cursor| {
            Ok((
                cursor.timestamp,
                cursor
                    .id
                    .parse::<i64>()
                    .map_err(|_| bridge::AppError::InvalidParam {
                        field: "cursor".into(),
                        reason: "invalid message id".into(),
                    })?,
            ))
        })
        .transpose()?;
    // Read from MessageStore, not the legacy Storage chat_messages table: the
    // send and receive paths persist into MessageStore, so reading Storage here
    // hid every message the app itself produced.
    let mut rows = runtime
        .message_store()
        .get_messages_for_topic_before(topic.as_bytes(), before, params.limit as usize + 1)
        .map_err(db_error)?;
    let has_more = rows.len() > params.limit as usize;
    rows.truncate(params.limit as usize);
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let timestamp = row.timestamp_ms;
        let id = row.id;
        let delivery_state = row.delivery_state;
        let Some(bytes) = row.signed_bytes else {
            return Err(bridge::AppError::Internal(
                "stored message has no signed envelope".into(),
            ));
        };
        let (sender, message, _sent_at) =
            boru_core::chat_core::SignedMessage::verify_and_decode(&bytes).map_err(db_error)?;
        let (kind, body) = match message {
            boru_core::chat_core::Message::Message { text } => ("text".to_owned(), text),
            other => ("event".to_owned(), format!("{other:?}")),
        };
        items.push(bridge::dto::MessageHistoryItem {
            id: id.to_string(),
            conversation_id: conversation_id.to_owned(),
            sender_id: sender.to_string(),
            timestamp_ms: timestamp.max(0) as u64,
            kind,
            body,
            delivery_status: match delivery_state.to_ascii_lowercase().as_str() {
                "queued" => Some(bridge::dto::DeliveryStatusDto::Queued),
                "sent" => Some(bridge::dto::DeliveryStatusDto::Sent),
                "delivered" => Some(bridge::dto::DeliveryStatusDto::Delivered),
                "seen" => Some(bridge::dto::DeliveryStatusDto::Seen),
                "failed" => Some(bridge::dto::DeliveryStatusDto::Failed),
                _ => None,
            },
        });
    }
    let next_cursor = if has_more {
        items.last().map(|item| {
            bridge::dto::MessageHistoryCursor::new(bridge::encode_cursor(
                &bridge::MessageCursor {
                    timestamp: item.timestamp_ms as i64,
                    id: item.id.clone(),
                },
            ))
        })
    } else {
        None
    };
    Ok(bridge::dto::MessageHistoryPage {
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        items,
        next_cursor,
    })
}

#[tauri::command]
async fn get_messages_page(
    state: State<'_, AppState>,
    conversation_id: String,
    cursor: Option<String>,
    limit: Option<u32>,
    request_id: String,
) -> Result<bridge::dto::MessageHistoryPage, bridge::AppError> {
    let request_cancel = page_cancel::RequestCancel::new();
    state
        .page_requests
        .lock()
        .map_err(db_error)?
        .insert(request_id.clone(), request_cancel.clone());
    let page_requests = state.page_requests.clone();
    let _request_guard = PageRequestGuard {
        requests: page_requests.clone(),
        id: request_id.clone(),
    };
    let runtime = state.runtime.clone();
    let result = page_cancel::run_cancellable_blocking(request_cancel, move || {
        let guard = runtime.lock().map_err(db_error)?;
        let runtime = guard
            .as_ref()
            .ok_or_else(|| bridge::AppError::Internal("runtime unavailable".into()))?;
        load_messages_page(runtime, &conversation_id, cursor, limit, Some(request_id))
    })
    .await;
    result
}

#[tauri::command]
fn cancel_messages_page(
    state: State<'_, AppState>,
    request_id: String,
) -> Result<(), bridge::AppError> {
    let requests = state.page_requests.lock().map_err(db_error)?;
    if let Some(request) = requests.get(&request_id) {
        request.cancel();
    }
    Ok(())
}

#[tauri::command]
async fn get_contacts(state: State<'_, AppState>) -> Result<Vec<ContactDto>, bridge::AppError> {
    with_runtime(state, contacts_inner).await
}

#[tauri::command]
async fn get_network_status(
    state: State<'_, AppState>,
) -> Result<NetworkHealthSnapshot, bridge::AppError> {
    with_runtime(state, network_status_inner).await
}

#[tauri::command]
async fn get_settings(
    state: State<'_, AppState>,
) -> Result<bridge::SettingsSummary, bridge::AppError> {
    with_runtime(state, settings_inner).await
}

#[tauri::command]
async fn update_settings(
    state: State<'_, AppState>,
    preferences: settings::DesktopPreferences,
) -> Result<bridge::SettingsSummary, bridge::AppError> {
    preferences.validate().map_err(|reason| bridge::AppError::InvalidParam {
        field: "preferences".into(),
        reason,
    })?;
    with_runtime(state, move |runtime| {
        let value = preferences.encode().map_err(bridge::AppError::Internal)?;
        runtime.storage().kv_set(settings::SETTINGS_KEY, &value).map_err(db_error)?;
        settings_inner(runtime)
    }).await
}

use std::time::Duration;
use boru_core::media_handles::{MediaHandleError, MediaHandleRegistry, MAX_CHUNK_BYTES};

struct MediaState(Arc<MediaHandleRegistry>);

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum MediaIpcError { InvalidHandle, Expired, Unauthorized, WrongType, InvalidContentType, TooLarge, InvalidChunk, Cancelled, Io }
impl From<MediaHandleError> for MediaIpcError {
    fn from(error: MediaHandleError) -> Self {
        match error { MediaHandleError::InvalidHandle => Self::InvalidHandle, MediaHandleError::Expired => Self::Expired, MediaHandleError::Unauthorized => Self::Unauthorized, MediaHandleError::WrongType => Self::WrongType, MediaHandleError::InvalidContentType => Self::InvalidContentType, MediaHandleError::TooLarge => Self::TooLarge, MediaHandleError::InvalidChunk => Self::InvalidChunk, MediaHandleError::Cancelled => Self::Cancelled, MediaHandleError::Io => Self::Io }
    }
}
#[derive(Serialize)]
struct MediaHandleDto { handle: String, max_chunk_bytes: usize }
// Authorization identity is derived from Tauri, never from caller-supplied IPC data.
fn owner(window: &tauri::WebviewWindow) -> String { window.label().to_owned() }

fn request_header<'a>(request: &'a tauri::ipc::Request<'_>, name: &str) -> Result<&'a str, MediaIpcError> {
    request.headers().get(name).and_then(|value| value.to_str().ok()).ok_or(MediaIpcError::InvalidChunk)
}

#[tauri::command]
async fn media_begin_upload(window: tauri::WebviewWindow, state: tauri::State<'_, MediaState>, content_type: String) -> Result<MediaHandleDto, MediaIpcError> {
    let registry = state.0.clone(); let owner = owner(&window);
    let handle = tauri::async_runtime::spawn_blocking(move || registry.begin_upload(&owner, &content_type)).await.map_err(|_| MediaIpcError::Io)??;
    Ok(MediaHandleDto { handle, max_chunk_bytes: MAX_CHUNK_BYTES })
}
#[tauri::command]
async fn media_write_chunk(window: tauri::WebviewWindow, state: tauri::State<'_, MediaState>, request: tauri::ipc::Request<'_>) -> Result<u64, MediaIpcError> {
    let handle = request_header(&request, "handle")?.to_owned();
    let offset = request_header(&request, "offset")?.parse().map_err(|_| MediaIpcError::InvalidChunk)?;
    let bytes = match request.body() { tauri::ipc::InvokeBody::Raw(bytes) => bytes.clone(), tauri::ipc::InvokeBody::Json(_) => return Err(MediaIpcError::InvalidChunk) };
    if bytes.len() > MAX_CHUNK_BYTES { return Err(MediaIpcError::InvalidChunk); }
    let registry = state.0.clone(); let owner = owner(&window);
    tauri::async_runtime::spawn_blocking(move || registry.write_chunk(&owner, &handle, offset, &bytes)).await.map_err(|_| MediaIpcError::Io)?.map_err(Into::into)
}
#[tauri::command]
async fn media_finish_upload(window: tauri::WebviewWindow, state: tauri::State<'_, MediaState>, handle: String) -> Result<u64, MediaIpcError> {
    let registry = state.0.clone(); let owner = owner(&window);
    tauri::async_runtime::spawn_blocking(move || registry.finish_upload(&owner, &handle)).await.map_err(|_| MediaIpcError::Io)?.map_err(Into::into)
}
#[tauri::command]
async fn media_read_chunk(window: tauri::WebviewWindow, state: tauri::State<'_, MediaState>, request: tauri::ipc::Request<'_>) -> Result<tauri::ipc::Response, MediaIpcError> {
    let handle = request_header(&request, "handle")?.to_owned();
    let offset = request_header(&request, "offset")?.parse().map_err(|_| MediaIpcError::InvalidChunk)?;
    let limit: usize = request_header(&request, "limit")?.parse().map_err(|_| MediaIpcError::InvalidChunk)?;
    if limit == 0 || limit > MAX_CHUNK_BYTES { return Err(MediaIpcError::InvalidChunk); }
    let registry = state.0.clone(); let owner = owner(&window);
    let bytes = tauri::async_runtime::spawn_blocking(move || registry.read_chunk(&owner, &handle, offset, limit)).await.map_err(|_| MediaIpcError::Io)?.map_err(MediaIpcError::from)?;
    Ok(tauri::ipc::Response::new(bytes))
}
#[tauri::command]
async fn media_cancel(window: tauri::WebviewWindow, state: tauri::State<'_, MediaState>, handle: String) -> Result<(), MediaIpcError> {
    let registry = state.0.clone(); let owner = owner(&window);
    tauri::async_runtime::spawn_blocking(move || registry.cancel(&owner, &handle)).await.map_err(|_| MediaIpcError::Io)?.map_err(Into::into)
}

pub fn run() {
    let media_registry = Arc::new(MediaHandleRegistry::new(Duration::from_secs(15 * 60), boru_core::media_handles::MAX_MEDIA_BYTES).expect("create private media directory"));
    let app = tauri::Builder::default()
        .manage(AppState {
            runtime: Arc::new(Mutex::new(None)),
            peer_projections: Arc::new(Mutex::new(Default::default())),
            tunnel_service: Arc::new(Mutex::new(None)),
            whisper_handle: Arc::new(Mutex::new(None)),
            whisper_events_rx: Arc::new(Mutex::new(None)),
            runtime_handles: Arc::new(Mutex::new(None)),
            page_requests: Arc::new(Mutex::new(HashMap::new())),
            sent_command_ids: Arc::new(Mutex::new(std::collections::HashSet::new())),
            data_dir: Arc::new(Mutex::new(None)),
        })
        .manage(MediaState(media_registry))
        .invoke_handler(production_command_handler())
        .setup(|app| {
            // Tauri's application config directory is stable across launches;
            // do not create a new identity when a window is recreated.
            let data_dir: PathBuf = app
                .path()
                .app_data_dir()
                .map_err(|error| anyhow::anyhow!("resolve Boru profile directory: {error}"))?;
            let runtime_state = app.state::<AppState>().runtime.clone();
            *app.state::<AppState>().data_dir.lock().map_err(|_| anyhow::anyhow!("UI preferences path lock poisoned"))? = Some(data_dir.clone());
            let state = app.state::<AppState>();
            let event_handle = app.handle().clone();
            app.manage(IdentityState { data_dir: data_dir.clone(), runtime: runtime_state.clone(), runtime_event_forwarder: Arc::new(move |receivers| { let _ = spawn_runtime_event_forwarders(event_handle.clone(), receivers); }), tunnel_service: state.tunnel_service.clone(), whisper_handle: state.whisper_handle.clone(), whisper_events_rx: state.whisper_events_rx.clone(), runtime_handles: state.runtime_handles.clone() });
            if identity::probe(&data_dir).map_err(|error| anyhow::anyhow!("identity startup probe failed: {error}"))? == StartupState::Existing {
                let raw = std::fs::read_to_string(data_dir.join("secret_key.txt"))?;
                let key = iroh::SecretKey::from_str(raw.trim()).map_err(|_| anyhow::anyhow!("invalid existing identity"))?;
                let config = DesktopRuntimeConfig { data_dir, secret_key: Some(key), relay_mode: iroh::RelayMode::Default, bind_port: 0, enable_mdns: true, enable_dht: true, publish_direct_addresses: false };
                let (runtime, handles) = tauri::async_runtime::block_on(DesktopRuntime::start_from_config(config)).map_err(|error| anyhow::anyhow!("start Boru runtime: {error:#}"))?;
                let event_receivers = subscribe_runtime_event_receivers(&runtime);
                restore_accepted_direct_conversations(&runtime).map_err(|error| anyhow::anyhow!("restore accepted direct conversations: {error}"))?;
                { let state = app.state::<AppState>(); *state.tunnel_service.lock().map_err(|_| anyhow::anyhow!("tunnel state lock poisoned"))? = Some(handles.tunnel_service.clone()); *state.whisper_handle.lock().map_err(|_| anyhow::anyhow!("whisper state lock poisoned"))? = Some(handles.whisper_handle.clone()); *state.whisper_events_rx.lock().map_err(|_| anyhow::anyhow!("whisper receiver state lock poisoned"))? = Some(handles.whisper_events_rx.clone()); *state.runtime_handles.lock().map_err(|_| anyhow::anyhow!("runtime handles lock poisoned"))? = Some(handles); }
                *runtime_state.lock().map_err(|_| anyhow::anyhow!("Boru runtime state lock poisoned"))? = Some(runtime);
                let _ = spawn_runtime_event_forwarders(app.handle().clone(), event_receivers);
            }
            restore_window_geometry(app)?;
            Ok(())
        })
        .build(tauri::generate_context!()).expect("failed to initialize Boru desktop");
    let mut pending_geometry: Option<ui_preferences::WindowGeometry> = None;
    let mut last_flush: Option<std::time::Instant> = None;
    app.run(move |handle, event| match event {
        tauri::RunEvent::WindowEvent { label, event: window_event, .. } if label == "main" => {
            if matches!(window_event, tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_)) {
                if let Some(window) = handle.get_webview_window("main") {
                    if let (Ok(position), Ok(size)) = (window.outer_position(), window.inner_size()) {
                        let geometry = ui_preferences::WindowGeometry { x: position.x, y: position.y, width: size.width, height: size.height };
                        pending_geometry = Some(geometry);
                        let due = last_flush.map_or(true, |at| at.elapsed() >= std::time::Duration::from_millis(500));
                        if due { persist_window_geometry(handle, geometry); pending_geometry = None; last_flush = Some(std::time::Instant::now()); }
                    }
                }
            }
        }
        tauri::RunEvent::Exit => {
            if let Some(geometry) = pending_geometry.take() { persist_window_geometry(handle, geometry); }
            let runtime = { let state = handle.state::<AppState>(); state.runtime.lock().ok().and_then(|mut guard| guard.take()) };
            if let Some(mut runtime) = runtime { let _ = tauri::async_runtime::block_on(runtime.stop()); }
        }
        _ => {}
    });
}

fn unix_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default() }

fn persist_window_geometry(handle: &tauri::AppHandle, geometry: ui_preferences::WindowGeometry) {
    let state = handle.state::<AppState>();
    if let Err(error) = ui_preferences::persist_window_geometry(&state, geometry) {
        eprintln!("Boru: could not persist window geometry: {error}");
    }
}

/// Place the main window at its saved geometry before it becomes visible, then
/// always show it so a missing or stale file can never leave the app invisible.
fn restore_window_geometry(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let preferences = ui_preferences::load_current(&app.state::<AppState>());
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| anyhow::anyhow!("main window is missing from the app configuration"))?;
    if preferences.remember_window_geometry {
        if let Some(saved) = preferences.window {
            let displays: Vec<(i32, i32, u32, u32)> = window
                .available_monitors()
                .unwrap_or_default()
                .iter()
                .map(|monitor| {
                    let position = monitor.position();
                    let size = monitor.size();
                    (position.x, position.y, size.width, size.height)
                })
                .collect();
            let geometry = ui_preferences::restore_geometry(saved, &displays);
            window.set_size(tauri::PhysicalSize::new(geometry.width, geometry.height))?;
            window.set_position(tauri::PhysicalPosition::new(geometry.x, geometry.y))?;
        }
    }
    window.show()?;
    Ok(())
}

#[cfg(test)]
mod peer_command_tests {
    use super::*;

    #[test]
    fn direct_message_requires_mutual_friendship() {
        assert!(authorize_direct_message(boru_core::friends::FriendRelationship::Friends).is_ok());
        for relationship in [
            boru_core::friends::FriendRelationship::NotFriend,
            boru_core::friends::FriendRelationship::Blocked,
        ] {
            assert!(matches!(authorize_direct_message(relationship), Err(bridge::AppError::Conflict)));
        }
    }

    #[test]
    fn invalid_peer_identity_is_a_typed_error() {
        assert!(iroh::PublicKey::from_str("not-a-public-key").is_err());
        let error = bridge::AppError::InvalidParam {
            field: "peer_id".into(),
            reason: "invalid public key".into(),
        };
        assert!(error.to_json().contains("INVALID_PARAM"));
    }
}
