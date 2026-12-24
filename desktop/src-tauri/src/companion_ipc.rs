use crate::{bridge::AppError, AppState};
use serde::{Deserialize, Serialize};
use tauri::State;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InviteRequest {
    pub routing_hints: Vec<String>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteResponse {
    pub invitation: String,
    pub expires_at_ms: u64,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaimStatusRequest {
    pub invitation_id: String,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimStatusResponse {
    pub status: String,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaimRequest {
    pub invitation_id: String,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionResponse {
    pub changed: bool,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceDto {
    pub registration_id: String,
    pub device_id: String,
    pub grant_revision: i64,
    pub revoked: bool,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RevokeRequest {
    pub registration_id: String,
}

fn bad_id(field: &'static str) -> AppError {
    AppError::InvalidParam {
        field: field.into(),
        reason: "must be 32 hexadecimal characters".into(),
    }
}
fn decode_id(value: &str, field: &'static str) -> Result<[u8; 16], AppError> {
    if value.len() != 32 || !value.is_ascii() {
        return Err(bad_id(field));
    }
    let bytes = (0..value.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&value[i..i + 2], 16).map_err(|_| bad_id(field)))
        .collect::<Result<Vec<_>, _>>()?;
    bytes.try_into().map_err(|_| bad_id(field))
}
fn manager(
    state: &AppState,
) -> Result<boru_core::companion_protocol::CompanionLinkManager, AppError> {
    let guard = state
        .runtime
        .lock()
        .map_err(|_| AppError::Internal("runtime state lock poisoned".into()))?;
    let runtime = guard
        .as_ref()
        .ok_or_else(|| AppError::Internal("runtime unavailable".into()))?;
    // Runtime presence is the trusted local identity/session; actor identity is never provided by IPC.
    Ok(runtime.companion_link_manager().clone())
}
fn map_error(error: boru_core::companion_protocol::CompanionLinkError) -> AppError {
    use boru_core::companion_protocol::CompanionLinkError as E;
    match error {
        E::Disabled => AppError::Conflict,
        E::Expired => AppError::InvalidParam {
            field: "invitationId".into(),
            reason: "invitation expired".into(),
        },
        E::UnknownClaim => AppError::NotFound {
            entity: "claim".into(),
            id: String::new(),
        },
        E::Persistence => AppError::Db("companion access persistence failed".into()),
        E::InvalidInvitation => AppError::InvalidParam {
            field: "invitation".into(),
            reason: "invalid invitation".into(),
        },
        _ => AppError::InvalidParam {
            field: "invitation".into(),
            reason: "companion request rejected".into(),
        },
    }
}

#[tauri::command]
pub fn companion_invite(
    state: State<'_, AppState>,
    request: InviteRequest,
) -> Result<InviteResponse, AppError> {
    let manager = manager(&state)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let runtime = state
        .runtime
        .lock()
        .map_err(|_| AppError::Internal("runtime state lock poisoned".into()))?;
    let endpoint = runtime
        .as_ref()
        .ok_or_else(|| AppError::Internal("runtime unavailable".into()))?
        .endpoint()
        .id()
        .to_string();
    drop(runtime);
    let invitation = manager
        .create_invitation(endpoint, request.routing_hints, now)
        .map_err(map_error)?;
    Ok(InviteResponse {
        invitation: invitation.encode().map_err(map_error)?,
        expires_at_ms: invitation.expires_at_ms,
    })
}
#[tauri::command]
pub fn companion_claim_status(
    state: State<'_, AppState>,
    request: ClaimStatusRequest,
) -> Result<ClaimStatusResponse, AppError> {
    let id = decode_id(&request.invitation_id, "invitationId")?;
    Ok(ClaimStatusResponse {
        status: manager(&state)?.claim_status(&id).to_owned(),
    })
}
#[tauri::command]
pub fn companion_approve(
    state: State<'_, AppState>,
    request: ClaimRequest,
) -> Result<ActionResponse, AppError> {
    let id = decode_id(&request.invitation_id, "invitationId")?;
    Ok(ActionResponse {
        changed: manager(&state)?.approve(id, true).map_err(map_error)?,
    })
}
#[tauri::command]
pub fn companion_deny(
    state: State<'_, AppState>,
    request: ClaimRequest,
) -> Result<ActionResponse, AppError> {
    let id = decode_id(&request.invitation_id, "invitationId")?;
    Ok(ActionResponse {
        changed: manager(&state)?.deny(id).map_err(map_error)?,
    })
}
#[tauri::command]
pub fn companion_list(state: State<'_, AppState>) -> Result<Vec<DeviceDto>, AppError> {
    Ok(manager(&state)?
        .list_devices()
        .map_err(map_error)?
        .into_iter()
        .map(|d| DeviceDto {
            registration_id: d.registration_id,
            device_id: d.device_id,
            grant_revision: d.grant_revision,
            revoked: d.revoked,
        })
        .collect())
}
#[tauri::command]
pub fn companion_revoke(
    state: State<'_, AppState>,
    request: RevokeRequest,
) -> Result<ActionResponse, AppError> {
    let id = decode_id(&request.registration_id, "registrationId")?;
    Ok(ActionResponse {
        changed: manager(&state)?.revoke(&id).map_err(map_error)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invitation_ids_decode_exactly_16_bytes_and_reject_bad_input() {
        let decoded = decode_id("00112233445566778899aabbccddeeff", "invitationId").unwrap();
        assert_eq!(decoded, [0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77,
            0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]);
        assert!(decode_id("001122", "invitationId").is_err());
        assert!(decode_id("00112233445566778899aabbccddeefg", "invitationId").is_err());
        assert!(decode_id("００112233445566778899aabbccddeeff", "invitationId").is_err());
    }

    #[test]
    fn claim_status_response_has_typed_status_field() {
        let response = ClaimStatusResponse { status: "pending".into() };
        assert_eq!(serde_json::to_string(&response).unwrap(), r#"{"status":"pending"}"#);
    }

    #[test]
    fn companion_errors_map_without_exposing_manager_details() {
        use boru_core::companion_protocol::CompanionLinkError as E;
        assert!(matches!(map_error(E::Persistence), AppError::Db(message) if message == "companion access persistence failed"));
        assert!(matches!(map_error(E::UnknownClaim), AppError::NotFound { entity, id } if entity == "claim" && id.is_empty()));
    }
}
