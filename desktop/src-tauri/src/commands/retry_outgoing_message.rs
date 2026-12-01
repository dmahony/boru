//! Manual retry for one durable room-outbox row.

/// Make a queued/failed outgoing room message immediately eligible for the
/// DesktopRuntime's normal retry loop. Returns false for missing or terminal rows.
#[tauri::command]
pub async fn retry_outgoing_message(
    state: tauri::State<'_, crate::AppState>,
    event_id: u64,
) -> Result<bool, crate::bridge::AppError> {
    crate::with_runtime(state, move |runtime| {
        runtime
            .storage()
            .retry_room_outgoing_now(event_id)
            .map_err(crate::db_error)
    })
    .await
}
