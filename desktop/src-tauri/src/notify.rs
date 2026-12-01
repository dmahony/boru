//! Narrow Rust API for privacy-conscious OS notifications.
use std::sync::{
    atomic::{AtomicI32, Ordering},
    Mutex,
};
use std::collections::{HashMap, VecDeque};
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

const MAX_CLICK_ROUTES: usize = 256;

/// Bound routes so untapped notifications cannot grow state indefinitely.
#[derive(Default)]
struct RouteMap { routes: HashMap<i32, ClickPayload>, order: VecDeque<i32> }
impl RouteMap {
    fn insert(&mut self, id: i32, payload: ClickPayload) {
        self.routes.insert(id, payload);
        self.order.retain(|old| *old != id);
        self.order.push_back(id);
        while self.order.len() > MAX_CLICK_ROUTES {
            if let Some(oldest) = self.order.pop_front() { self.routes.remove(&oldest); }
        }
    }
    fn take(&mut self, id: i32) -> Option<ClickPayload> {
        self.order.retain(|old| *old != id);
        self.routes.remove(&id)
    }
}
pub struct ClickRoutes(Mutex<RouteMap>);
impl Default for ClickRoutes {
    fn default() -> Self { Self(Mutex::new(RouteMap::default())) }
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
            .and_then(|mut routes| routes.take(id));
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
    app.notification()
        .builder()
        .title(payload.title.clone())
        .body(payload.body.clone())
        .id(id)
        .show()?;
    app.state::<ClickRoutes>()
        .0
        .lock()
        .map_err(|_| anyhow::anyhow!("notification route map poisoned"))?
        .insert(id, ClickPayload {
            conversation_id: payload.conversation_id.clone(),
            message_id: payload.item_id.clone(),
            notification_id: payload.notification_id.clone(),
        });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn route_map_evicts_oldest_and_consumes_clicks_once() {
        let mut routes = RouteMap::default();
        routes.insert(1, ClickPayload { conversation_id: "a".into(), message_id: "1".into(), notification_id: "n1".into() });
        for id in 2..=(MAX_CLICK_ROUTES as i32 + 1) {
            routes.insert(id, ClickPayload { conversation_id: "b".into(), message_id: id.to_string(), notification_id: format!("n{id}") });
        }
        assert!(routes.take(1).is_none());
        assert!(routes.take(MAX_CLICK_ROUTES as i32 + 1).is_some());
        assert!(routes.take(MAX_CLICK_ROUTES as i32 + 1).is_none());
        assert_eq!(routes.routes.len(), MAX_CLICK_ROUTES - 1);
    }
}
