use std::str::FromStr;

use boru_core::proto::TopicId;
use serde::Deserialize;
use tauri::State;

use crate::{bridge::{AppError, dto::{MessageDto, OpenRoomResponse, RoomSummary}}, rooms::RoomClient, AppState};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenRoomRequest {
    conversation_id: String,
}

/// Open a room using `{ conversationId }` and return `{ room, messages, nextCursor }`.
/// The first history page defaults to 50 messages. Its deterministic requestId is
/// `open_room:{conversation_id}:0`.
#[tauri::command]
pub async fn open_room(
    state: State<'_, AppState>,
    request: OpenRoomRequest,
) -> Result<OpenRoomResponse, AppError> {
    let runtime_arc = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime_arc.lock().map_err(|e| AppError::Db(e.to_string()))?;
        let runtime = guard.as_ref().ok_or_else(|| AppError::Internal("runtime unavailable".into()))?;
        let topic_id = TopicId::from_str(&request.conversation_id).map_err(|_| AppError::InvalidParam {
            field: "conversationId".into(), reason: "must be a topic identifier".into(),
        })?;
        let conversation_id = *topic_id.as_bytes();
        let snapshot = runtime.get_app_snapshot();
        let room = RoomClient::room_summary(&snapshot, conversation_id).ok_or_else(|| AppError::NotFound {
            entity: "room".into(), id: request.conversation_id.clone(),
        })?;
        // join_room owns a persistent per-topic sender cache; never use a temporary RoomClient.
        tauri::async_runtime::block_on(runtime.join_room(conversation_id))
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let page = crate::load_messages_page(runtime, &request.conversation_id, None, Some(50),
            Some(format!("open_room:{}:0", request.conversation_id)))?;
        let messages = page.items.into_iter().map(|item| MessageDto {
            id: item.id, conversation_id: item.conversation_id, sender_id: item.sender_id,
            timestamp_ms: item.timestamp_ms, kind: item.kind, body: item.body,
            delivery_status: item.delivery_status, attachment_handle: None,
        }).collect();
        let room = RoomSummary {
            id: room.id, name: room.name, last_message_summary: None, unread_count: 0,
        };
        Ok(OpenRoomResponse { room, messages, next_cursor: page.next_cursor.map(|cursor| cursor.as_str().to_owned()) })
    }).await.map_err(|e| AppError::Internal(e.to_string()))?
}
