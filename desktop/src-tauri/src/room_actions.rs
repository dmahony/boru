//! Typed room lifecycle IPC commands. Unsupported moderation/member-list
//! operations intentionally are not registered until core contracts exist.
use serde::{Deserialize, Serialize};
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
