//! Narrow Rust API for privacy-conscious OS notifications.
//!
//! Callers must pass display-safe strings; routing identifiers belong in the
//! notification id/click payload, never in the visible title or body.
use tauri_plugin_notification::NotificationExt;

/// Visible notification text. Keep sensitive message content out unless the
/// caller has explicitly applied the user's notification privacy policy.
#[derive(Clone, Debug)]
pub struct Payload {
    pub title: String,
    pub body: String,
    pub id: Option<i32>,
}

/// Emit one OS notification from Rust. This deliberately exposes no arbitrary
/// plugin command or capability to the frontend.
pub fn show<R: tauri::Runtime>(app: &tauri::AppHandle<R>, payload: Payload) -> anyhow::Result<()> {
    let mut notification = app.notification().builder().title(payload.title).body(payload.body);
    if let Some(id) = payload.id {
        notification = notification.id(id);
    }
    notification.show()?;
    Ok(())
}

/// Register once during app setup to forward OS notification taps/actions.
pub fn on_action<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    handler: impl Fn(&tauri_plugin_notification::ActionPerformed) + Send + Sync + 'static,
) -> anyhow::Result<()> {
    app.notification().on_action(handler)?;
    Ok(())
}
