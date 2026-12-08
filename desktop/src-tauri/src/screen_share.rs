use std::{str::FromStr, sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex}, thread::JoinHandle};

use boru_core::screen_share::{host::{run_host_session, HostCommand}, permissions::{Capability, UnmanagedRoomPermissionHook}, session::SessionEvent};
use serde::Serialize;
use tauri::{Emitter, Manager, State};
use tokio::sync::mpsc;

const EVENT: &str = "boru://screen-share-session";
const EVENT_CAPACITY: usize = 32;
const MAX_EVENT_TEXT: usize = 256;

pub struct ScreenShareState(Arc<Mutex<Option<HostSession>>>);

impl Default for ScreenShareState {
    fn default() -> Self { Self(Arc::new(Mutex::new(None))) }
}

pub fn stop_all(state: &ScreenShareState) {
    if let Ok(mut guard) = state.0.lock() {
        if let Some(session) = guard.take() { session.stop.store(true, Ordering::Release); }
    }
}

struct HostSession {
    stop: Arc<AtomicBool>,
    commands: mpsc::Sender<HostCommand>,
    _thread: JoinHandle<()>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionNotice {
    kind: &'static str,
    session_id: String,
    peer_id: Option<String>,
    detail: Option<String>,
}

fn clip(text: &str) -> String { text.chars().take(MAX_EVENT_TEXT).collect() }

fn notice(event: SessionEvent) -> Option<SessionNotice> {
    let (session_id, kind, peer_id, detail) = match event {
        SessionEvent::Invitation { session_id, host_id, .. } => (session_id, "invitation", Some(host_id.to_string()), None),
        SessionEvent::NegotiationInvitation { session_id, host_id, .. } => (session_id, "negotiationInvitation", Some(host_id.to_string()), None),
        SessionEvent::Accepted { session_id, peer_id } => (session_id, "accepted", Some(peer_id.to_string()), None),
        SessionEvent::Rejected { session_id, reason } => (session_id, "rejected", None, Some(clip(&reason))),
        SessionEvent::Ended { session_id } => (session_id, "ended", None, None),
        SessionEvent::Reconnecting { session_id } => (session_id, "reconnecting", None, None),
        SessionEvent::Reconnected { session_id } => (session_id, "reconnected", None, None),
        SessionEvent::ControlRequest { session_id, peer_id, .. } => (session_id, "controlRequest", Some(peer_id.to_string()), None),
        SessionEvent::ControlChanged { session_id, active, .. } => (session_id, "controlChanged", None, Some(active.to_string())),
        SessionEvent::SourcesEnumerated { session_id, sources } => (session_id, "sourcesEnumerated", None, Some(sources.len().min(16).to_string())),
        SessionEvent::SourceChanged { session_id, title, width, height, .. } => (session_id, "sourceChanged", None, Some(format!("{}:{}x{}", clip(&title), width, height))),
        SessionEvent::SourceUnavailable { session_id, reason, .. } => (session_id, "sourceUnavailable", None, Some(clip(&reason))),
        SessionEvent::AudioState { session_id, enabled, error } => (session_id, "audioState", None, Some(error.map(|s| clip(&s)).unwrap_or_else(|| enabled.to_string()))),
        SessionEvent::ClipboardReceived { .. } | SessionEvent::CursorShape { .. } | SessionEvent::CursorPosition { .. } | SessionEvent::Metrics { .. } => return None,
    };
    Some(SessionNotice { kind, session_id: format!("{:?}", session_id), peer_id, detail })
}

#[tauri::command]
pub fn start_screen_share(window: tauri::WebviewWindow, app: tauri::AppHandle, app_state: State<'_, super::AppState>, sessions: State<'_, ScreenShareState>, peer_id: String) -> Result<(), String> {
    let peer = iroh::PublicKey::from_str(&peer_id).map_err(|_| "invalid_peer".to_owned())?;
    let mut slot = sessions.0.lock().map_err(|_| "screen_share_state_error")?;
    if slot.is_some() { return Err("screen_share_already_active".to_owned()); }
    let (endpoint, local_public) = {
        let runtime = app_state.runtime.lock().map_err(|_| "runtime_error")?;
        let runtime = runtime.as_ref().ok_or_else(|| "runtime_unavailable".to_owned())?;
        (runtime.endpoint().clone(), runtime.endpoint().id())
    };
    let (events_tx, mut events_rx) = mpsc::channel(EVENT_CAPACITY);
    let (commands, commands_rx) = mpsc::channel(8);
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let thread = std::thread::Builder::new().name("boru-tauri-screen-share".into()).spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("screen-share runtime");
        runtime.block_on(run_host_session(endpoint, peer, local_public, 0, events_tx, thread_stop, commands_rx, Arc::new(UnmanagedRoomPermissionHook)));
    }).map_err(|_| "screen_share_start_failed".to_owned())?;
    let owner = window.label().to_owned();
    let state = sessions.0.clone();
    tauri::async_runtime::spawn(async move {
        while let Some(event) = events_rx.recv().await {
            let ended = matches!(event, SessionEvent::Ended { .. });
            if let Some(notice) = notice(event) {
                if let Some(window) = app.get_webview_window(&owner) { let _ = window.emit(EVENT, notice); }
            }
            if ended {
                if let Ok(mut guard) = state.lock() { guard.take(); }
                break;
            }
        }
    });
    *slot = Some(HostSession { stop, commands, _thread: thread });
    Ok(())
}

#[tauri::command]
pub fn stop_screen_share(sessions: State<'_, ScreenShareState>) -> Result<(), String> {
    let mut guard = sessions.0.lock().map_err(|_| "screen_share_state_error")?;
    if let Some(session) = guard.take() { session.stop.store(true, Ordering::Release); }
    Ok(())
}

#[tauri::command]
pub fn grant_screen_share_control(sessions: State<'_, ScreenShareState>, pointer: bool, keyboard: bool) -> Result<(), String> {
    if !pointer && !keyboard { return Err("empty_control_grant".to_owned()); }
    let guard = sessions.0.lock().map_err(|_| "screen_share_state_error")?;
    let session = guard.as_ref().ok_or_else(|| "screen_share_not_active".to_owned())?;
    let mut capabilities = Vec::with_capacity(2);
    if pointer { capabilities.push(Capability::ControlPointer); }
    if keyboard { capabilities.push(Capability::ControlKeyboard); }
    session.commands.try_send(HostCommand::GrantControl(capabilities)).map_err(|_| "screen_share_command_unavailable".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lifecycle_state_is_idle_by_default_and_stop_is_idempotent() {
        let state = ScreenShareState::default();
        assert!(state.0.lock().unwrap().is_none());
        let stop = Arc::new(AtomicBool::new(false));
        let (commands, _receiver) = mpsc::channel(1);
        let thread = std::thread::spawn(|| {});
        *state.0.lock().unwrap() = Some(HostSession { stop: stop.clone(), commands, _thread: thread });
        stop_all(&state);
        stop_all(&state);
        assert!(stop.load(Ordering::Acquire));
        assert!(state.0.lock().unwrap().is_none());
        assert_eq!(clip(&"x".repeat(MAX_EVENT_TEXT + 3)).len(), MAX_EVENT_TEXT);
    }
}
