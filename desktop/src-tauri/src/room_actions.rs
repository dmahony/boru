//! Typed room lifecycle IPC commands backed by the shared core facade.
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::{bridge::AppError, AppState};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinRoomRequest { pub ticket: String }

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRoomResponse { pub topic: Vec<u8>, pub ticket: String }

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinedRoomResponse { pub topic: Vec<u8> }

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryRoomDto {
    pub room_id: String,
    pub name: String,
    pub description: String,
    pub member_count: Option<u32>,
    pub tags: Vec<String>,
    pub expires_at_secs: u64,
}

fn internal(error: impl std::fmt::Display) -> AppError { AppError::Internal(error.to_string()) }

#[tauri::command]
pub async fn create_room(state: State<'_, AppState>) -> Result<CreateRoomResponse, AppError> {
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(internal)?;
        let runtime = guard.as_ref().ok_or_else(|| AppError::Internal("runtime unavailable".into()))?;
        let (topic, ticket) = tauri::async_runtime::block_on(boru_core::room_lifecycle::create_room(runtime)).map_err(internal)?;
        Ok(CreateRoomResponse { topic: topic.as_bytes().to_vec(), ticket })
    }).await.map_err(internal)?
}

#[tauri::command]
pub async fn join_room(state: State<'_, AppState>, request: JoinRoomRequest) -> Result<JoinedRoomResponse, AppError> {
    if request.ticket.trim().is_empty() { return Err(AppError::InvalidParam { field: "ticket".into(), reason: "must not be empty".into() }); }
    if request.ticket.len() > 16 * 1024 { return Err(AppError::InvalidParam { field: "ticket".into(), reason: "exceeds maximum length".into() }); }
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(internal)?;
        let runtime = guard.as_ref().ok_or_else(|| AppError::Internal("runtime unavailable".into()))?;
        let decoded = boru_core::room_ticket::decode_room_ticket(&request.ticket).map_err(|error| AppError::InvalidParam { field: "ticket".into(), reason: format!("invalid room ticket: {error:?}") })?;
        let peers = match &decoded.invitation {
            boru_core::room_ticket::DecodedInvitation::ManagedV1(invitation) => invitation.ticket.peers.iter().map(|addr| addr.id).collect(),
            boru_core::room_ticket::DecodedInvitation::ManagedV2(invitation) => invitation.ticket.peers.iter().map(|addr| addr.id).collect(),
            boru_core::room_ticket::DecodedInvitation::Room(boru_core::chat_core::protocol::RoomInvitation::Legacy(ticket)) => ticket.peers.iter().map(|addr| addr.id).collect(),
            boru_core::room_ticket::DecodedInvitation::Room(boru_core::chat_core::protocol::RoomInvitation::Stable(_)) => Vec::new(),
        };
        let joined = tauri::async_runtime::block_on(boru_core::room_lifecycle::join_by_ticket(runtime, &request.ticket, peers)).map_err(internal)?;
        Ok(JoinedRoomResponse { topic: joined.topic.as_bytes().to_vec() })
    }).await.map_err(internal)?
}

#[tauri::command]
pub async fn leave_room(state: State<'_, AppState>, topic: Vec<u8>) -> Result<(), AppError> {
    let bytes: [u8; 32] = topic.try_into().map_err(|_| AppError::InvalidParam { field: "topic".into(), reason: "must contain exactly 32 bytes".into() })?;
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(internal)?;
        let runtime = guard.as_ref().ok_or_else(|| AppError::Internal("runtime unavailable".into()))?;
        tauri::async_runtime::block_on(boru_core::room_lifecycle::leave_room(runtime, boru_core::proto::TopicId::from_bytes(bytes))).map_err(internal)
    }).await.map_err(internal)?
}

#[tauri::command]
pub async fn accept_invitation(state: State<'_, AppState>, ticket: String) -> Result<JoinedRoomResponse, AppError> {
    join_room(state, JoinRoomRequest { ticket }).await
}

#[tauri::command]
pub async fn list_directory(state: State<'_, AppState>) -> Result<Vec<DirectoryRoomDto>, AppError> {
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(internal)?;
        let runtime = guard.as_ref().ok_or_else(|| AppError::Internal("runtime unavailable".into()))?;
        boru_core::room_lifecycle::directory_query(runtime).map(|entries| entries.into_iter().map(|entry| DirectoryRoomDto {
            room_id: entry.advert.room_id.to_string(),
            name: entry.advert.room_name,
            description: entry.advert.short_description,
            member_count: entry.advert.approximate_member_count,
            tags: entry.advert.tags,
            expires_at_secs: entry.advert.expires_after_secs as u64,
        }).collect()).map_err(internal)
    }).await.map_err(internal)?
}
