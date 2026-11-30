//! Narrow Rust API for privacy-conscious OS notifications.
use std::sync::{
    atomic::{AtomicI32, Ordering},
    Mutex,
};
use tauri::{Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

static NEXT_ID: AtomicI32 = AtomicI32::new(1);
const CLICK_EVENT: &str = "boru://notification-clicked";

#[derive(Clone, Debug, serde::Serialize)]
struct ClickPayload {
    conversation_id: String,
    message_id: String,
    notification_id: String,
}

/// IDs associate native actions with full opaque deep-link payloads without
/// placing routing identifiers in visible notification text.
pub struct ClickRoutes(Mutex<std::collections::HashMap<i32, ClickPayload>>);
impl Default for ClickRoutes {
    fn default() -> Self {
        Self(Mutex::new(std::collections::HashMap::new()))
    }
}

pub fn register_action_handler<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> anyhow::Result<()> {
    let app_handle = app.clone();
    app.notification().on_action(move |action| {
        if action.action_id() != "tap" {
            return;
        }
        let Some(id) = action.notification().map(|notification| notification.id()) else {
            return;
        };
        let payload = app_handle
            .state::<ClickRoutes>()
            .0
            .lock()
            .ok()
            .and_then(|mut routes| routes.remove(&id));
        if let Some(payload) = payload {
            let _ = app_handle.emit(CLICK_EVENT, payload);
        }
    })?;
    Ok(())
}

pub fn show<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    payload: &boru_core::notification_policy::NotificationPayload,
) -> anyhow::Result<()> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed).max(1);
    app.state::<ClickRoutes>()
        .0
        .lock()
        .map_err(|_| anyhow::anyhow!("notification route map poisoned"))?
        .insert(
            id,
            ClickPayload {
                conversation_id: payload.conversation_id.clone(),
                message_id: payload.item_id.clone(),
                notification_id: payload.notification_id.clone(),
            },
        );
    app.notification()
        .builder()
        .title(payload.title.clone())
        .body(payload.body.clone())
        .id(id)
        .show()?;
    Ok(())
}
