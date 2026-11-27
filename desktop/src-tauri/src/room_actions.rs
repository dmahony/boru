//! Typed room lifecycle and managed-room authorization IPC commands.
use serde::{Deserialize, Serialize};
use boru_core::authorization::{AuthorizationAction, AuthorizationEvent, AuthorizationState, Role};
use boru_core::TopicId;
use tauri::State;

use crate::{bridge::AppError, AppState};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinRoomRequest {
    pub ticket: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRoomResponse {
    pub topic: [u8; 32],
    pub ticket: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinRoomResponse {
    pub topic: [u8; 32],
}

fn runtime_error(error: impl std::fmt::Display) -> AppError {
    AppError::Internal(boru_core::room_lifecycle::normalize_error(error).to_string())
}

#[tauri::command]
pub async fn create_room(state: State<'_, AppState>) -> Result<CreateRoomResponse, AppError> {
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(runtime_error)?;
        let runtime = guard.as_ref().ok_or_else(|| AppError::Internal("runtime unavailable".into()))?;
        let (topic, ticket) = tauri::async_runtime::block_on(boru_core::room_lifecycle::create_room_action(runtime)).map_err(runtime_error)?;
        Ok(CreateRoomResponse { topic: *topic.as_bytes(), ticket })
    }).await.map_err(runtime_error)?
}

#[tauri::command]
pub async fn join_room(state: State<'_, AppState>, request: JoinRoomRequest) -> Result<JoinRoomResponse, AppError> {
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(runtime_error)?;
        let runtime = guard.as_ref().ok_or_else(|| AppError::Internal("runtime unavailable".into()))?;
        // Admission policy and managed authorization are centralized in the core
        // invitation service. Never trust identity supplied by the IPC caller.
        let accepted = boru_core::invitation_acceptance::accept_room_invitation(
            &request.ticket,
            Some(runtime.storage().as_ref()),
        )
        .map_err(runtime_error)?;
        let peers = accepted.ticket.peers.iter().map(|peer| peer.id).collect();
        let joined = tauri::async_runtime::block_on(
            boru_core::room_lifecycle::join_room_action(runtime, &request.ticket, peers),
        )
        .map_err(runtime_error)?;
        Ok(JoinRoomResponse { topic: *joined.topic.as_bytes() })
    }).await.map_err(runtime_error)?
}

#[tauri::command]
pub async fn leave_room(state: State<'_, AppState>, topic: Vec<u8>) -> Result<(), AppError> {
    let topic: [u8; 32] = topic.try_into().map_err(|_| AppError::InvalidParam { field: "topic".into(), reason: "must contain exactly 32 bytes".into() })?;
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(runtime_error)?;
        let runtime = guard.as_ref().ok_or_else(|| AppError::Internal("runtime unavailable".into()))?;
        tauri::async_runtime::block_on(boru_core::room_lifecycle::leave_room_action(runtime, boru_core::TopicId::from_bytes(topic))).map_err(runtime_error)
    }).await.map_err(runtime_error)?
}


#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomMemberDto { pub public_key: String, pub role: Role, pub is_banned: bool }
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomMemberRequest { pub topic: Vec<u8> }
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomModerationRequest { pub topic: Vec<u8>, pub member: String }
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomRoleRequest { pub topic: Vec<u8>, pub member: String, pub role: Role }

fn member_key(value: &str) -> Result<iroh::PublicKey, AppError> {
    value.parse().map_err(|e| AppError::InvalidParam { field: "member".into(), reason: format!("invalid public key: {e}") })
}
fn auth_state(runtime: &boru_core::desktop_runtime::DesktopRuntime, topic: TopicId) -> Result<AuthorizationState, AppError> {
    runtime.storage().load_room_authorization(&topic).map_err(runtime_error)?
        .map(|(state, _)| state).ok_or_else(|| AppError::InvalidParam { field: "topic".into(), reason: "room has no managed authorization policy".into() })
}
fn make_auth_event(runtime: &boru_core::desktop_runtime::DesktopRuntime, topic: TopicId, member: iroh::PublicKey, action: AuthorizationAction) -> Result<(AuthorizationState, AuthorizationEvent), AppError> {
    let mut current = auth_state(runtime, topic)?;
    let actor = runtime.secret_key();
    let event = AuthorizationEvent::sign(&actor, topic, current.last_sequence().saturating_add(1), member, action).map_err(runtime_error)?;
    current.apply(&event).map_err(runtime_error)?;
    runtime.storage().save_room_authorization(&topic, &current, &event).map_err(runtime_error)?;
    Ok((current, event))
}
#[tauri::command]
pub async fn list_room_members(state: State<'_, AppState>, request: RoomMemberRequest) -> Result<Vec<RoomMemberDto>, AppError> {
    let topic: [u8;32] = request.topic.try_into().map_err(|_| AppError::InvalidParam { field:"topic".into(), reason:"must contain exactly 32 bytes".into() })?;
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard=runtime.lock().map_err(runtime_error)?; let runtime=guard.as_ref().ok_or_else(||AppError::Internal("runtime unavailable".into()))?;
        let state=auth_state(runtime, TopicId::from_bytes(topic))?;
        Ok(state.members().iter().map(|(key, role)| RoomMemberDto { public_key:key.to_string(), role:*role, is_banned:state.is_banned(key) }).collect())
    }).await.map_err(runtime_error)?
}
async fn moderate(state: State<'_, AppState>, request: RoomModerationRequest, action: AuthorizationAction) -> Result<(), AppError> {
    let topic:[u8;32]=request.topic.try_into().map_err(|_|AppError::InvalidParam{field:"topic".into(),reason:"must contain exactly 32 bytes".into()})?;
    let target=member_key(&request.member)?; let runtime=state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard=runtime.lock().map_err(runtime_error)?;
        let runtime=guard.as_ref().ok_or_else(||AppError::Internal("runtime unavailable".into()))?;
        let (_,event)=make_auth_event(runtime,TopicId::from_bytes(topic),target,action)?;
        let payload=postcard::to_stdvec(&event).map_err(runtime_error)?;
        let bytes=postcard::to_stdvec(&boru_core::chat_core::Message::RoomAuthorization { event: payload }).map_err(runtime_error)?;
        tauri::async_runtime::block_on(runtime.broadcast_room(topic,bytes)).map_err(runtime_error)
    }).await.map_err(runtime_error)?
}
#[tauri::command]
pub async fn ban_room_member(state: State<'_, AppState>, request: RoomModerationRequest) -> Result<(), AppError> { moderate(state,request,AuthorizationAction::Ban).await }
#[tauri::command]
pub async fn change_room_member_role(state: State<'_, AppState>, request: RoomRoleRequest) -> Result<(), AppError> { moderate(state,RoomModerationRequest{topic:request.topic,member:request.member},AuthorizationAction::ChangeRole{role:request.role}).await }
