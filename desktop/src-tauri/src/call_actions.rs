use boru_core::{call::{CallId, CallKind}, desktop_runtime::DesktopRuntime};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use tauri::State;

use crate::{bridge::AppError, AppState};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartCallRequest { pub peer_id: String, pub kind: CallKind }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallIdRequest { pub call_id: String }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallToggleRequest { pub call_id: String, pub enabled: bool }
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartedCall { pub call_id: String }
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CallNotice {
    Incoming { call_id: String, peer_id: String, call_kind: CallKind },
    OutgoingRinging { call_id: String, peer_id: String },
    Connecting { call_id: String },
    Active { call_id: String, peer_id: String, call_kind: CallKind },
    MediaStateChanged { call_id: String, audio_muted: bool, video_enabled: bool },
    Ended { call_id: String, reason: String },
    Failed { call_id: Option<String>, reason: String },
}

#[tauri::command]
pub async fn poll_call_event(state: State<'_, AppState>) -> Result<Option<CallNotice>, AppError> {
    let receiver = state.runtime_handles.lock().map_err(|e| AppError::Db(e.to_string()))?.as_ref().map(|h| h.call_events_rx.clone()).ok_or_else(|| AppError::Internal("call runtime unavailable".into()))?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut rx = receiver.try_lock().map_err(|_| AppError::Internal("call event receiver busy".into()))?;
        use boru_core::call::manager::CallEvent;
        let Ok(event) = rx.try_recv() else { return Ok(None) };
        let notice = match event {
            CallEvent::Incoming { call_id, peer, kind } => CallNotice::Incoming { call_id: hex::encode(call_id.as_bytes()), peer_id: peer.to_string(), call_kind: kind },
            CallEvent::OutgoingRinging { call_id, peer } => CallNotice::OutgoingRinging { call_id: hex::encode(call_id.as_bytes()), peer_id: peer.to_string() },
            CallEvent::Connecting { call_id } => CallNotice::Connecting { call_id: hex::encode(call_id.as_bytes()) },
            CallEvent::Active { call_id, peer, kind } => CallNotice::Active { call_id: hex::encode(call_id.as_bytes()), peer_id: peer.to_string(), call_kind: kind },
            CallEvent::MediaStateChanged { call_id, audio_muted, video_enabled } => CallNotice::MediaStateChanged { call_id: hex::encode(call_id.as_bytes()), audio_muted, video_enabled },
            CallEvent::Ended { call_id, reason } => CallNotice::Ended { call_id: hex::encode(call_id.as_bytes()), reason: format!("{reason:?}") },
            CallEvent::Failed { call_id, reason } => CallNotice::Failed { call_id: call_id.map(|id| hex::encode(id.as_bytes())), reason: format!("{reason:?}") },
            // Media payloads and high-frequency stats never cross JSON IPC.
            CallEvent::MediaReceived { .. } | CallEvent::MediaMalformed { .. } | CallEvent::Stats(_) | CallEvent::AdaptationChanged(_) => return Ok(None),
        };
        Ok(Some(notice))
    }).await.map_err(|e| AppError::Db(e.to_string()))?
}

fn call_handle(runtime: &DesktopRuntime) -> boru_core::call::manager::CallHandle { runtime.call_handle.clone() }
async fn handle(state: &State<'_, AppState>) -> Result<boru_core::call::manager::CallHandle, AppError> {
    let runtime = state.runtime.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = runtime.lock().map_err(|e| AppError::Db(e.to_string()))?;
        guard.as_ref().map(call_handle).ok_or_else(|| AppError::Internal("runtime unavailable".into()))
    }).await.map_err(|e| AppError::Db(e.to_string()))?
}
fn parse_id(id: &str) -> Result<CallId, AppError> {
    let bytes = hex::decode(id).map_err(|_| AppError::InvalidParam { field: "callId".into(), reason: "must be a 32-character hexadecimal call ID".into() })?;
    let bytes: [u8;16] = bytes.try_into().map_err(|_| AppError::InvalidParam { field: "callId".into(), reason: "must be a 32-character hexadecimal call ID".into() })?;
    Ok(CallId::from_bytes(bytes))
}
#[tauri::command]
pub async fn start_call(state: State<'_, AppState>, request: StartCallRequest) -> Result<StartedCall, AppError> {
    let peer = iroh::PublicKey::from_str(&request.peer_id).map_err(|_| AppError::InvalidParam { field: "peerId".into(), reason: "invalid peer identity".into() })?;
    let handle = handle(&state).await?;
    let result = match request.kind { CallKind::Voice => handle.start_voice_call(peer).await, CallKind::Video => handle.start_video_call(peer).await };
    result.map(|id| StartedCall { call_id: hex::encode(id.as_bytes()) }).map_err(|error| AppError::Internal(format!("Call could not start. Check microphone/camera permission and device availability: {error}")))
}
#[tauri::command]
pub async fn accept_call(state: State<'_, AppState>, request: CallIdRequest) -> Result<(), AppError> { handle(&state).await?.accept(parse_id(&request.call_id)?).await.map_err(|e| AppError::Internal(format!("Could not accept call: {e}"))) }
#[tauri::command]
pub async fn reject_call(state: State<'_, AppState>, request: CallIdRequest) -> Result<(), AppError> { handle(&state).await?.reject(parse_id(&request.call_id)?).await.map_err(|e| AppError::Internal(format!("Could not reject call: {e}"))) }
#[tauri::command]
pub async fn stop_call(state: State<'_, AppState>, request: CallIdRequest) -> Result<(), AppError> { handle(&state).await?.hangup(parse_id(&request.call_id)?).await.map_err(|e| AppError::Internal(format!("Could not stop call: {e}"))) }
#[tauri::command]
pub async fn set_call_muted(state: State<'_, AppState>, request: CallToggleRequest) -> Result<(), AppError> { handle(&state).await?.set_muted(parse_id(&request.call_id)?, request.enabled).await.map_err(|e| AppError::Internal(format!("Could not change microphone state: {e}"))) }
#[tauri::command]
pub async fn set_call_deafened(state: State<'_, AppState>, request: CallToggleRequest) -> Result<(), AppError> { handle(&state).await?.set_deafened(parse_id(&request.call_id)?, request.enabled).await.map_err(|e| AppError::Internal(format!("Could not change speaker state: {e}"))) }
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[tauri::command]
pub async fn set_call_camera(state: State<'_, AppState>, request: CallToggleRequest) -> Result<(), AppError> { handle(&state).await?.set_camera_enabled(parse_id(&request.call_id)?, request.enabled).await.map_err(|e| AppError::Internal(format!("Could not change camera state: {e}"))) }

#[cfg(test)]
mod tests {
    use super::parse_id;
    #[test]
    fn call_id_validation_rejects_malformed_values() {
        assert!(parse_id("xyz").is_err());
        assert!(parse_id("0000000000000000").is_ok());
    }
}
