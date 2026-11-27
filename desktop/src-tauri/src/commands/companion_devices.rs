//! Durable linked companion-device commands.

use crate::bridge::AppError;
use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionDeviceDto {
    registration_id: String,
    device_id: String,
    grant_revision: i64,
    revoked: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevokeCompanionDeviceResponse {
    revoked: bool,
}

/// List registrations directly from SQLite, including revoked devices.
#[tauri::command]
pub async fn list_companion_devices(
    state: tauri::State<'_, crate::AppState>,
) -> Result<Vec<CompanionDeviceDto>, AppError> {
    crate::with_runtime(state, |runtime| {
        let registrations = runtime
            .message_store()
            .device_registrations()
            .map_err(crate::db_error)?;
        Ok(registrations
            .into_iter()
            .map(|device| CompanionDeviceDto {
                registration_id: hex::encode(device.registration_id),
                device_id: hex::encode(device.device_id),
                grant_revision: device.grant_revision,
                revoked: device.revoked,
            })
            .collect())
    })
    .await
}

/// Revoke a linked device by its registration identifier.
#[tauri::command]
pub async fn revoke_companion_device(
    state: tauri::State<'_, crate::AppState>,
    registration_id: String,
) -> Result<RevokeCompanionDeviceResponse, AppError> {
    let registration_id = hex::decode(&registration_id).map_err(|_| AppError::InvalidParam {
        field: "registration_id".into(),
        reason: "must be a hexadecimal registration identifier".into(),
    })?;
    crate::with_runtime(state, move |runtime| {
        let changed = runtime
            .message_store()
            .revoke_device(&registration_id)
            .map_err(crate::db_error)?;
        if !changed {
            return Err(AppError::NotFound {
                entity: "companion device".into(),
                id: hex::encode(registration_id),
            });
        }
        Ok(RevokeCompanionDeviceResponse { revoked: true })
    })
    .await
}
