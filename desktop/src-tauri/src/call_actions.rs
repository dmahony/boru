use crate::{bridge::AppError, AppState};
use boru_core::call::{CallId, CallKind};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use tauri::State;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartCallRequest {
    peer_id: String,
    kind: CallKind,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallIdRequest {
    call_id: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallToggleRequest {
    call_id: String,
    enabled: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartedCall {
    call_id: String,
}
#[derive(Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum CallNotice {
    Incoming {
        call_id: String,
        peer_id: String,
        call_kind: CallKind,
    },
    OutgoingRinging {
        call_id: String,
        peer_id: String,
    },
    Connecting {
        call_id: String,
    },
    Active {
        call_id: String,
        peer_id: String,
        call_kind: CallKind,
    },
    MediaStateChanged {
        call_id: String,
        audio_muted: bool,
        video_enabled: bool,
    },
    Ended {
        call_id: String,
        reason: String,
    },
    Failed {
        call_id: Option<String>,
        reason: String,
    },
}

fn id_string(id: CallId) -> String {
    id.as_bytes().iter().map(|b| format!("{b:02x}")).collect()
}
fn parse_id(id: &str) -> Result<CallId, AppError> {
    if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(AppError::InvalidParam {
            field: "callId".into(),
            reason: "must be a 32-character hexadecimal call ID".into(),
        });
    }
    let mut bytes = [0u8; 16];
    for (index, pair) in id.as_bytes().chunks_exact(2).enumerate() {
        let text = std::str::from_utf8(pair).map_err(|_| AppError::InvalidParam {
            field: "callId".into(),
            reason: "invalid call ID".into(),
        })?;
        bytes[index] = u8::from_str_radix(text, 16).map_err(|_| AppError::InvalidParam {
            field: "callId".into(),
            reason: "invalid call ID".into(),
        })?;
    }
    Ok(CallId::from_bytes(bytes))
}
async fn call_handle(
    state: &State<'_, AppState>,
) -> Result<boru_core::call::manager::CallHandle, AppError> {
    let handles = state.runtime_handles.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let guard = handles
            .lock()
            .map_err(|error| AppError::Db(error.to_string()))?;
        guard
            .as_ref()
            .map(|handles| handles.call_handle.clone())
            .ok_or_else(|| AppError::Internal("call runtime unavailable".into()))
    })
    .await
    .map_err(|error| AppError::Db(error.to_string()))?
}

#[tauri::command]
pub async fn start_call(
    state: State<'_, AppState>,
    request: StartCallRequest,
) -> Result<StartedCall, AppError> {
    let peer = iroh::PublicKey::from_str(&request.peer_id).map_err(|_| AppError::InvalidParam {
        field: "peerId".into(),
        reason: "invalid peer identity".into(),
    })?;
    let handle = call_handle(&state).await?;
    let result = match request.kind {
        CallKind::Voice => handle.start_voice_call(peer).await,
        CallKind::Video => handle.start_video_call(peer).await,
    };
    result.map(|id| StartedCall { call_id: id_string(id) }).map_err(|error| AppError::Internal(format!("Call could not start; check peer authorization and microphone/camera permissions: {error}")))
}

#[tauri::command]
pub async fn poll_call_event(state: State<'_, AppState>) -> Result<Option<CallNotice>, AppError> {
    let receiver = state
        .runtime_handles
        .lock()
        .map_err(|e| AppError::Db(e.to_string()))?
        .as_ref()
        .map(|handles| handles.call_events_rx.clone())
        .ok_or_else(|| AppError::Internal("call runtime unavailable".into()))?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut rx = receiver
            .try_lock()
            .map_err(|_| AppError::Internal("call event receiver busy".into()))?;
        use boru_core::call::manager::CallEvent;
        loop {
            let Ok(event) = rx.try_recv() else {
                return Ok(None);
            };
            let notice = match event {
                CallEvent::Incoming {
                    call_id,
                    peer,
                    kind,
                } => CallNotice::Incoming {
                    call_id: id_string(call_id),
                    peer_id: peer.to_string(),
                    call_kind: kind,
                },
                CallEvent::OutgoingRinging { call_id, peer } => CallNotice::OutgoingRinging {
                    call_id: id_string(call_id),
                    peer_id: peer.to_string(),
                },
                CallEvent::Connecting { call_id } => CallNotice::Connecting {
                    call_id: id_string(call_id),
                },
                CallEvent::Active {
                    call_id,
                    peer,
                    kind,
                } => CallNotice::Active {
                    call_id: id_string(call_id),
                    peer_id: peer.to_string(),
                    call_kind: kind,
                },
                CallEvent::MediaStateChanged {
                    call_id,
                    audio_muted,
                    video_enabled,
                } => CallNotice::MediaStateChanged {
                    call_id: id_string(call_id),
                    audio_muted,
                    video_enabled,
                },
                CallEvent::Ended { call_id, reason } => CallNotice::Ended {
                    call_id: id_string(call_id),
                    reason: format!("{reason:?}"),
                },
                CallEvent::Failed { call_id, reason } => CallNotice::Failed {
                    call_id: call_id.map(id_string),
                    reason: format!("{reason:?}"),
                },
                CallEvent::MediaReceived { .. }
                | CallEvent::MediaMalformed { .. }
                | CallEvent::Stats(_)
                | CallEvent::AdaptationChanged(_) => continue,
            };
            return Ok(Some(notice));
        }
    })
    .await
    .map_err(|e| AppError::Db(e.to_string()))?
}

#[tauri::command]
pub async fn accept_call(
    state: State<'_, AppState>,
    request: CallIdRequest,
) -> Result<(), AppError> {
    call_handle(&state)
        .await?
        .accept(parse_id(&request.call_id)?)
        .await
        .map_err(|e| AppError::Internal(format!("Could not accept call: {e}")))
}
#[tauri::command]
pub async fn reject_call(
    state: State<'_, AppState>,
    request: CallIdRequest,
) -> Result<(), AppError> {
    call_handle(&state)
        .await?
        .reject(parse_id(&request.call_id)?)
        .await
        .map_err(|e| AppError::Internal(format!("Could not reject call: {e}")))
}
#[tauri::command]
pub async fn stop_call(state: State<'_, AppState>, request: CallIdRequest) -> Result<(), AppError> {
    call_handle(&state)
        .await?
        .hangup(parse_id(&request.call_id)?)
        .await
        .map_err(|e| AppError::Internal(format!("Could not end call: {e}")))
}
#[tauri::command]
pub async fn set_call_muted(
    state: State<'_, AppState>,
    request: CallToggleRequest,
) -> Result<(), AppError> {
    call_handle(&state)
        .await?
        .set_muted(parse_id(&request.call_id)?, request.enabled)
        .await
        .map_err(|e| AppError::Internal(format!("Could not change microphone state: {e}")))
}
#[tauri::command]
pub async fn set_call_deafened(
    state: State<'_, AppState>,
    request: CallToggleRequest,
) -> Result<(), AppError> {
    call_handle(&state)
        .await?
        .set_deafened(parse_id(&request.call_id)?, request.enabled)
        .await
        .map_err(|e| AppError::Internal(format!("Could not change speaker state: {e}")))
}
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[tauri::command]
pub async fn set_call_camera(
    state: State<'_, AppState>,
    request: CallToggleRequest,
) -> Result<(), AppError> {
    call_handle(&state)
        .await?
        .set_camera_enabled(parse_id(&request.call_id)?, request.enabled)
        .await
        .map_err(|e| AppError::Internal(format!("Could not change camera state: {e}")))
}

#[cfg(test)]
mod tests {
    use super::{id_string, parse_id, CallNotice};
    use boru_core::call::CallId;
    #[test]
    fn call_id_round_trips_and_rejects_malformed_values() {
        let id = CallId::from_bytes([0xab; 16]);
        assert_eq!(parse_id(&id_string(id)).unwrap(), id);
        assert!(parse_id("xyz").is_err());
        assert!(parse_id("0000000000000000").is_err());
    }

    #[test]
    fn call_notice_json_matches_the_react_lifecycle_contract() {
        let notice = CallNotice::Incoming {
            call_id: "ab".repeat(16),
            peer_id: "peer-key".into(),
            call_kind: boru_core::call::CallKind::Video,
        };
        assert_eq!(
            serde_json::to_value(notice).unwrap(),
            serde_json::json!({
                "kind": "incoming",
                "callId": "ab".repeat(16),
                "peerId": "peer-key",
                "callKind": "Video"
            })
        );
    }
}
