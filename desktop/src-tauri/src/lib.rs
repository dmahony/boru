pub mod bridge;
pub mod ui_preferences;
pub mod settings;
pub mod rooms;
mod list_rooms;
pub mod commands;
#[cfg(feature = "diagnostics-test")]
mod diagnostics_test;
mod page_cancel;
pub mod persistence;
pub mod identity;
mod tunnel_ipc;
mod room_actions;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    str::FromStr,
    sync::{Arc, Mutex},
};
use boru_core::ui_events::{EventCursor, ReplayResult, SequencedUiEvent};
use serde::Serialize;
use crate::identity::{IdentityState, StartupState};
use tauri::{Emitter, Manager, State};

const UI_EVENT: &str = "boru://ui-event";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedInvitationMetadata {
    pub id: String,
    pub room_id: String,
    pub owner: String,
}

#[derive(Default)]
pub struct InvitationStaging {
    pending: HashMap<String, (boru_core::invitation_ingress::VerifiedInvitation, StagedInvitationMetadata)>,
    issued: HashSet<String>,
}

impl InvitationStaging {
    /// Retain the opaque verified value; expose only display-safe confirmation metadata.
    pub fn stage(&mut self, verified: boru_core::invitation_ingress::VerifiedInvitation) -> StagedInvitationMetadata {
        let invitation = verified.clone().into_invitation();
        let room_id = invitation.ticket.topic.to_string();
        let owner = verified.owner.clone();
        let id = loop {
            let candidate = iroh::SecretKey::generate().public().to_string();
            if self.issued.insert(candidate.clone()) { break candidate; }
        };
        let metadata = StagedInvitationMetadata { id: id.clone(), room_id, owner };
        self.pending.insert(id, (verified, metadata.clone()));
        metadata
    }

    /// Consume a staged value once; consumed identifiers remain reserved.
    pub fn confirm(&mut self, id: &str) -> Option<boru_core::invitation_ingress::VerifiedInvitation> {
        self.pending.remove(id).map(|(verified, _)| verified)
    }

    pub fn pending_metadata(&self) -> Vec<StagedInvitationMetadata> {
        self.pending.values().map(|(_, metadata)| metadata.clone()).collect()
    }
}

pub fn stage_invitation(state: &AppState, verified: boru_core::invitation_ingress::VerifiedInvitation) -> Result<StagedInvitationMetadata, String> {
    let mut staging = state.invitations.lock().map_err(|_| "invitation staging state lock poisoned".to_owned())?;
    Ok(staging.stage(verified))
}

pub fn take_staged_invitation(state: &AppState, id: &str) -> Result<Option<boru_core::invitation_ingress::VerifiedInvitation>, String> {
    let mut staging = state.invitations.lock().map_err(|_| "invitation staging state lock poisoned".to_owned())?;
    Ok(staging.confirm(id))
}

/// Consume an invitation token before validating the live runtime identity or applying storage effects.
pub async fn accept_staged_invitation(state: &AppState, id: &str) -> Result<(), String> {
    let verified = take_staged_invitation(state, id)?
        .ok_or_else(|| "invitation is stale or already consumed".to_owned())?;
    let invitation = verified.into_invitation();
    let (local_id, session, storage) = {
        let runtime = state.runtime.lock().map_err(|_| "runtime state lock poisoned".to_owned())?;
        let runtime = runtime.as_ref().ok_or_else(|| "runtime unavailable".to_owned())?;
        runtime.invitation_acceptance_context()
    };
    if invitation.recipient != local_id {
        return Err("invitation recipient does not match the active identity".to_owned());
    }
    let peers = invitation.ticket.peers.iter().map(|peer| peer.id).collect();
    session.join_with_peers(*invitation.ticket.topic.as_bytes(), peers).await
        .map_err(|error| error.to_string())?;
    storage.accept_room_authorization_invitation_v2(&invitation)
        .map_err(|error| error.to_string())?;
    // Record the joined room membership like the ticket-join lifecycle path so
    // the read-only application snapshot reports the accepted room.
    storage.add_room_membership(&invitation.ticket.topic)
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
async fn accept_room_invitation(state: State<'_, AppState>, id: String) -> Result<(), String> {
    accept_staged_invitation(state.inner(), &id).await
}

#[tauri::command]
fn cancel_room_invitation(state: State<'_, AppState>, id: String) -> Result<(), String> {
    take_staged_invitation(state.inner(), &id)?
        .ok_or_else(|| "invitation is stale or already consumed".to_owned())?;
    Ok(())
}

#[tauri::command]
fn list_staged_room_invitations(state: State<'_, AppState>) -> Result<Vec<StagedInvitationMetadata>, String> {
    state.invitations.lock()
        .map(|staging| staging.pending_metadata())
        .map_err(|_| "invitation staging state lock poisoned".to_owned())
}

/// Validate an external `boru://invite?ticket=...` URI for the selected identity.
///
/// This is the desktop ingress seam: callers must retain and pass the returned
/// opaque verified value onward rather than extracting or reparsing its ticket.
pub fn parse_invitation_uri(
    input: &str,
    selected_identity: iroh::PublicKey,
) -> anyhow::Result<boru_core::invitation_ingress::VerifiedInvitation> {
    boru_core::invitation_ingress::parse_invitation_uri(input, selected_identity)
}

/// Validate `.boru-invite` file bytes for the selected identity.
///
/// `extension` is the suffix without a leading dot. File content parsing and
/// cryptographic/identity verification are delegated to the shared ingress API.
pub fn parse_invitation_file(
    extension: &str,
    bytes: &[u8],
    selected_identity: iroh::PublicKey,
) -> anyhow::Result<boru_core::invitation_ingress::VerifiedInvitation> {
    boru_core::invitation_ingress::parse_invitation_file(extension, bytes, selected_identity)
}

fn stage_invitation_uri_for_app(app: &tauri::AppHandle, uri: &str) {
    let Some(identity) = app.state::<IdentityState>().runtime.lock().ok()
        .and_then(|runtime| runtime.as_ref().map(|runtime| runtime.endpoint().id())) else { return; };
    let Ok(verified) = parse_invitation_uri(uri, identity) else { return; };
    let state = app.state::<AppState>();
    if let Ok(metadata) = stage_invitation(&state, verified) {
        let _ = app.emit("boru://invitation-staged", metadata);
    }
}

fn stage_invitation_file_for_app(app: &tauri::AppHandle, path: &std::path::Path) {
    if path.extension().and_then(std::ffi::OsStr::to_str) != Some("boru-invite") { return; }
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() && metadata.len() <= 64 * 1024 => metadata,
        _ => return,
    };
    let _ = metadata;
    // Only accept a regular, bounded invitation file; never interpret its bytes as a path.
    let Ok(file) = std::fs::File::open(path) else { return; };
    let mut bytes = Vec::new();
    let mut reader = std::io::Read::take(file, 64 * 1024 + 1);
    if std::io::Read::read_to_end(&mut reader, &mut bytes).is_err() || bytes.len() > 64 * 1024 { return; }
    let Some(identity) = app.state::<IdentityState>().runtime.lock().ok()
        .and_then(|runtime| runtime.as_ref().map(|runtime| runtime.endpoint().id())) else { return; };
    let Ok(verified) = parse_invitation_file("boru-invite", &bytes, identity) else { return; };
    let state = app.state::<AppState>();
    if let Ok(metadata) = stage_invitation(&state, verified) {
        let _ = app.emit("boru://invitation-staged", metadata);
    }
}

fn dispatch_invitation_source(app: &tauri::AppHandle, value: &str) {
    if value.starts_with("boru://invite?") {
        stage_invitation_uri_for_app(app, value);
    } else {
        let path = std::path::Path::new(value);
        stage_invitation_file_for_app(app, path);
    }
}

pub(crate) fn should_route_single_instance_argument(value: &str) -> bool {
    !value
        .get(..7)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("boru://"))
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
    discovery_service: Arc<Mutex<Option<boru_core::discovery_service::DiscoveryService>>>,
    pub(crate) tunnel_service: Arc<Mutex<Option<Arc<boru_core::tunnel::service::TunnelService>>>>,
    pub(crate) whisper_handle: Arc<Mutex<Option<boru_core::whisper::WhisperHandle>>>,
    pub(crate) whisper_events_rx: Arc<Mutex<Option<Arc<tokio::sync::Mutex<tokio::sync::mpsc::Receiver<boru_core::whisper::WhisperEvent>>>>>>,
    pub(crate) runtime_handles: Arc<Mutex<Option<boru_core::desktop_runtime::DesktopRuntimeHandles>>>,
    page_requests: Arc<Mutex<HashMap<String, page_cancel::RequestCancel>>>,
    sent_command_ids: Arc<Mutex<std::collections::HashSet<String>>>,
    data_dir: Arc<Mutex<Option<PathBuf>>>,
    invitations: Arc<Mutex<InvitationStaging>>,
}

#[cfg(test)]
mod test_fixture;
#[cfg(test)]
mod tests;

#[cfg_attr(not(test), allow(dead_code))]
fn command_handler<R: tauri::Runtime>() -> impl Fn(tauri::ipc::Invoke<R>) -> bool {
    tauri::generate_handler![
        get_bootstrap,
        list_conversations,
        get_messages_page,
        cancel_messages_page,
        get_contacts,
        get_network_status,
        get_settings,
        update_settings,
        ui_preferences::load_ui_preferences,
        ui_preferences::save_ui_preferences,
        get_app_snapshot,
        replay_ui_events,
        tunnel_ipc::tunnel_list, tunnel_ipc::scan_local_services, tunnel_ipc::revoke_tunnel,
        list_rooms,
        send_message,
        accept_room_invitation,
        cancel_room_invitation,
        list_staged_room_invitations,
        mark_read,
        commands::open_room::open_room,
        room_actions::create_room, room_actions::join_room, room_actions::leave_room,
        room_actions::accept_invitation, room_actions::list_directory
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
        let prepared = match runtime.application_commands().send_message(boru_core::application_commands::SendMessage { idempotency_key: admit_key, conversation_id, text: request.text, thread_target: request.thread_target }) {
            boru_core::application_commands::CommandOutcome::Applied(value) => value,
            boru_core::application_commands::CommandOutcome::Rejected(error) => return Err(match error.code {
                boru_core::application_commands::CommandErrorCode::InvalidInput => bridge::AppError::InvalidParam { field: "request".into(), reason: error.message.into() },
                boru_core::application_commands::CommandErrorCode::Conflict => bridge::AppError::Conflict,
                boru_core::application_commands::CommandErrorCode::Unavailable => bridge::AppError::Internal(error.message.into()),
            }),
        };
        Ok((prepared, runtime.room_sender_session()))
    }).await;
    let (prepared, session) = match admitted {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => { release_key(); return Err(error); }
        Err(error) => { release_key(); return Err(db_error(error)); }
    };
    let hash = prepared.message_hash;
    if session.broadcast(conversation_id, prepared.encoded.to_vec()).await.is_err() {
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
    Ok(contacts
        .into_iter()
        .map(|contact| ContactDto {
            id: contact
                .user_id
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
            display_name: contact
                .user_id
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
            status: ContactStatusDto::Accepted,
        })
        .collect())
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
        return Err(bridge::AppError::NotFound {
            entity: "conversation".into(),
            id: conversation_id.to_owned(),
        });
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
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            for argument in argv.iter().skip(1) {
                // The deep-link plugin owns boru:// delivery. Routing its URLs
                // here as well duplicates a single warm-start invitation.
                if should_route_single_instance_argument(argument) {
                    dispatch_invitation_source(app, argument);
                }
            }
        }))
        .plugin(tauri_plugin_deep_link::init())
        .manage(AppState {
            runtime: Arc::new(Mutex::new(None)),
            discovery_service: Arc::new(Mutex::new(None)),
            tunnel_service: Arc::new(Mutex::new(None)),
            whisper_handle: Arc::new(Mutex::new(None)),
            whisper_events_rx: Arc::new(Mutex::new(None)),
            runtime_handles: Arc::new(Mutex::new(None)),
            page_requests: Arc::new(Mutex::new(HashMap::new())),
            sent_command_ids: Arc::new(Mutex::new(std::collections::HashSet::new())),
            data_dir: Arc::new(Mutex::new(None)),
            invitations: Arc::new(Mutex::new(InvitationStaging::default())),
        })
        .manage(MediaState(media_registry))
        .invoke_handler(tauri::generate_handler![get_bootstrap, list_conversations, get_messages_page, cancel_messages_page, get_contacts, get_network_status, get_settings, update_settings, ui_preferences::load_ui_preferences, ui_preferences::save_ui_preferences, get_app_snapshot, replay_ui_events, tunnel_ipc::tunnel_list, tunnel_ipc::scan_local_services, tunnel_ipc::revoke_tunnel, list_rooms, send_message, accept_room_invitation, cancel_room_invitation, list_staged_room_invitations, mark_read, commands::open_room::open_room, room_actions::create_room, room_actions::join_room, room_actions::leave_room, room_actions::accept_invitation, room_actions::list_directory, media_begin_upload, media_write_chunk, media_finish_upload, media_read_chunk, media_cancel, identity::get_startup_state, identity::list_profiles, identity::select_identity, identity::create_identity, identity::update_alias,
            #[cfg(feature = "diagnostics-test")]
            diagnostics_test::test_diagnostics_ping
        ])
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
            app.manage(IdentityState { data_dir: data_dir.clone(), runtime: runtime_state.clone(), tunnel_service: state.tunnel_service.clone(), whisper_handle: state.whisper_handle.clone(), whisper_events_rx: state.whisper_events_rx.clone(), runtime_handles: state.runtime_handles.clone() });
            if identity::probe(&data_dir).map_err(|error| anyhow::anyhow!("identity startup probe failed: {error}"))? == StartupState::Existing {
                let raw = std::fs::read_to_string(data_dir.join("secret_key.txt"))?;
                let key = iroh::SecretKey::from_str(raw.trim()).map_err(|_| anyhow::anyhow!("invalid existing identity"))?;
                let config = DesktopRuntimeConfig { data_dir, secret_key: Some(key), relay_mode: iroh::RelayMode::Default, bind_port: 0, enable_mdns: true, enable_dht: true, publish_direct_addresses: false };
                let (mut runtime, handles) = tauri::async_runtime::block_on(DesktopRuntime::start_from_config(config)).map_err(|error| anyhow::anyhow!("start Boru runtime: {error:#}"))?;
                let discovery = match tauri::async_runtime::block_on(async {
                    boru_core::discovery_service::DiscoveryService::start(
                        runtime.gossip(),
                        boru_core::discovery_topic::discovery_topic(
                            boru_core::public_room::PublicNetwork::Mainnet,
                        ),
                        Vec::new(),
                        runtime.endpoint().id(),
                        runtime.secret_key(),
                    )
                    .await
                    .map(|service| service.with_endpoint(runtime.endpoint().clone()))
                }) {
                    Ok(service) => Some(service),
                    Err(error) => { eprintln!("Boru: room discovery unavailable: {error}"); None }
                };
                if let Some(service) = discovery.as_ref() { runtime.share_room_directory(service.room_directory()); }
                { let state = app.state::<AppState>(); *state.discovery_service.lock().map_err(|_| anyhow::anyhow!("discovery state lock poisoned"))? = discovery; *state.tunnel_service.lock().map_err(|_| anyhow::anyhow!("tunnel state lock poisoned"))? = Some(handles.tunnel_service.clone()); *state.whisper_handle.lock().map_err(|_| anyhow::anyhow!("whisper state lock poisoned"))? = Some(handles.whisper_handle.clone()); *state.whisper_events_rx.lock().map_err(|_| anyhow::anyhow!("whisper receiver state lock poisoned"))? = Some(handles.whisper_events_rx.clone()); *state.runtime_handles.lock().map_err(|_| anyhow::anyhow!("runtime handles lock poisoned"))? = Some(handles); }
                let mut receiver = runtime.subscribe_sequenced_ui_events();
                *runtime_state.lock().map_err(|_| anyhow::anyhow!("Boru runtime state lock poisoned"))? = Some(runtime);
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    loop { match receiver.recv().await {
                        Ok(event) => { let _ = handle.emit(UI_EVENT, envelope(&event)); }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => { let _ = handle.emit("boru://resnapshot-required", ()); }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }}
                });
            }
            restore_window_geometry(app)?;
            // The deep-link plugin reports cold-start URLs here and warm-start
            // URLs through the registered callback below.
            use tauri_plugin_deep_link::DeepLinkExt;
            if let Ok(Some(urls)) = app.deep_link().get_current() {
                for url in urls { dispatch_invitation_source(app.handle(), url.as_str()); }
            }
            let deep_link_handle = app.handle().clone();
            app.deep_link().on_open_url(move |event| {
                for url in event.urls() { dispatch_invitation_source(&deep_link_handle, url.as_str()); }
            });
            // File-open arguments are considered only when they end in the explicit
            // invitation extension; no file data is ever treated as a path.
            for argument in std::env::args().skip(1) {
                if std::path::Path::new(&argument).extension().and_then(std::ffi::OsStr::to_str) == Some("boru-invite") {
                    stage_invitation_file_for_app(app.handle(), std::path::Path::new(&argument));
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!()).expect("failed to initialize Boru desktop");
    let mut pending_geometry: Option<ui_preferences::WindowGeometry> = None;
    let mut last_flush: Option<std::time::Instant> = None;
    app.run(move |handle, event| match event {
        tauri::RunEvent::WindowEvent { label, event: tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }), .. } if label == "main" => {
            for path in paths {
                stage_invitation_file_for_app(handle, &path);
            }
        }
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
            let discovery = { let state = handle.state::<AppState>(); state.discovery_service.lock().ok().and_then(|mut guard| guard.take()) };
            if let Some(discovery) = discovery { tauri::async_runtime::block_on(discovery.stop()); }
            let runtime = { let state = handle.state::<AppState>(); state.runtime.lock().ok().and_then(|mut guard| guard.take()) };
            if let Some(mut runtime) = runtime { let _ = tauri::async_runtime::block_on(runtime.stop()); }
        }
        _ => {}
    });
}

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
