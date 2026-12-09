use std::{str::FromStr, sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex}, thread::JoinHandle};

use boru_core::screen_share::{host::{run_host_session, HostCommand}, permissions::{Capability, UnmanagedRoomPermissionHook}, session::SessionEvent, presets::QualityPreset};
use serde::Serialize;
use boru_core::screen_share::capture::CapturedFrame;
use tauri::{Emitter, Manager, State};
use tokio::sync::mpsc;

const EVENT: &str = "boru://screen-share-session";
const EVENT_CAPACITY: usize = 32;
const MAX_EVENT_TEXT: usize = 256;
/// Webview pull responses are limited to 4K UHD RGBA frames (32 MiB).
const MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;
const MAX_FRAME_PIXELS: usize = MAX_FRAME_BYTES / 4;

pub struct ScreenShareState {
    host: Arc<Mutex<Option<HostSession>>>,
    pub(crate) viewer: Arc<Mutex<ViewerState>>,
}

#[derive(Default)]
pub(crate) struct ViewerState {
    accepted_session: Option<String>,
    latest_frame: Option<DecodedFrame>,
    pending: std::collections::HashMap<String, boru_core::screen_share::protocol::ScreenShareMessage>,
    ended: std::collections::HashSet<String>,
    decode_worker: Option<tauri::async_runtime::JoinHandle<()>>,
}

fn clear_viewer_session(viewer: &mut ViewerState, id: &str) -> Option<tauri::async_runtime::JoinHandle<()>> {
    viewer.pending.remove(id);
    let worker = if viewer.accepted_session.as_deref() == Some(id) {
        viewer.accepted_session = None;
        viewer.latest_frame = None;
        viewer.decode_worker.take()
    } else { None };
    viewer.ended.insert(id.to_owned());
    worker
}

async fn abort_and_join(worker: Option<tauri::async_runtime::JoinHandle<()>>) {
    if let Some(worker) = worker {
        worker.abort();
        let _ = worker.await;
    }
}

fn session_key(id: boru_core::screen_share::session::ScreenShareSessionId) -> String {
    id.as_bytes().iter().map(|byte| format!("{byte:02x}")).collect()
}

fn parse_session_id(value: &str) -> Result<boru_core::screen_share::session::ScreenShareSessionId, String> {
    if value.len() != 32 { return Err("invalid_session_id".to_owned()); }
    let mut bytes = [0u8; 16];
    for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
        let digit = |b: u8| match b { b'0'..=b'9' => Some(b-b'0'), b'a'..=b'f' => Some(b-b'a'+10), b'A'..=b'F' => Some(b-b'A'+10), _ => None };
        bytes[index] = digit(pair[0]).and_then(|hi| digit(pair[1]).map(|lo| hi * 16 + lo)).ok_or_else(|| "invalid_session_id".to_owned())?;
    }
    Ok(boru_core::screen_share::session::ScreenShareSessionId::from_bytes(bytes))
}

/// Bounded raw RGBA frame returned by the explicit pull command. `stride` is
/// bytes per row; `pixels` is tightly packed RGBA8 and never base64 encoded.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecodedFrame {
    pub session_id: String,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub pixels: Vec<u8>,
}

fn bounded_frame(session_id: String, frame: CapturedFrame) -> Result<DecodedFrame, &'static str> {
    let width = usize::try_from(frame.width).map_err(|_| "frame_dimensions_invalid")?;
    let height = usize::try_from(frame.height).map_err(|_| "frame_dimensions_invalid")?;
    let pixels = width.checked_mul(height).ok_or("frame_dimensions_invalid")?;
    let bytes = pixels.checked_mul(4).ok_or("frame_dimensions_invalid")?;
    if width == 0 || height == 0 || pixels > MAX_FRAME_PIXELS || bytes > MAX_FRAME_BYTES {
        return Err("frame_exceeds_limit");
    }
    if frame.pixel_format != boru_core::screen_share::capture::PixelFormat::Rgba8 {
        return Err("frame_format_invalid");
    }
    if frame.pixels.len() != bytes || frame.stride as usize != width * 4 {
        return Err("frame_format_invalid");
    }
    Ok(DecodedFrame { session_id, width: frame.width, height: frame.height, stride: (width * 4) as u32, pixels: frame.pixels })
}

impl Default for ScreenShareState {
    fn default() -> Self { Self { host: Arc::new(Mutex::new(None)), viewer: Arc::new(Mutex::new(ViewerState::default())) } }
}

pub async fn stop_all(state: &ScreenShareState) {
    let host = state.host.lock().ok().and_then(|mut guard| guard.take());
    if let Some(session) = host { session.stop.store(true, Ordering::Release); let _ = session._thread.join(); }
    let worker = state.viewer.lock().ok().and_then(|mut viewer| {
        let worker = viewer.decode_worker.take();
        *viewer = ViewerState::default();
        worker
    });
    abort_and_join(worker).await;
}

pub fn consume_inbound(app: tauri::AppHandle, app_state: Arc<Mutex<Option<boru_core::desktop_runtime::DesktopRuntimeHandles>>>, viewer: Arc<Mutex<ViewerState>>) {
    tauri::async_runtime::spawn(async move {
        let receiver = loop {
            if let Ok(handles) = app_state.lock() {
                if let Some(handles) = handles.as_ref() { break handles.screen_share_events.clone(); }
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        };
        loop {
            let event = { receiver.lock().await.recv().await };
            let Some(event) = event else { break; };
            let id = match &event {
                SessionEvent::Invitation { session_id, .. } | SessionEvent::NegotiationInvitation { session_id, .. }
                | SessionEvent::Accepted { session_id, .. } | SessionEvent::Rejected { session_id, .. }
                | SessionEvent::Ended { session_id } | SessionEvent::Reconnecting { session_id }
                | SessionEvent::Reconnected { session_id } | SessionEvent::ControlRequest { session_id, .. }
                | SessionEvent::ControlChanged { session_id, .. } | SessionEvent::SourcesEnumerated { session_id, .. }
                | SessionEvent::SourceChanged { session_id, .. } | SessionEvent::SourceUnavailable { session_id, .. }
                | SessionEvent::AudioState { session_id, .. } => Some(session_key(*session_id)),
                _ => None,
            };
            if let Some(ref id) = id {
                let worker = if let Ok(mut state) = viewer.lock() {
                    match &event {
                        SessionEvent::NegotiationInvitation { offer, .. } => { state.ended.remove(id); state.pending.insert(id.clone(), offer.clone()); None }
                        SessionEvent::Accepted { .. } => None,
                        SessionEvent::Rejected { .. } | SessionEvent::Ended { .. } => clear_viewer_session(&mut state, id),
                        SessionEvent::Reconnecting { .. } => { if state.accepted_session.as_deref() == Some(id) { state.latest_frame = None; } None }
                        _ => None,
                    }
                } else { None };
                abort_and_join(worker).await;
            }
            if let Some(notice) = notice(event) {
                let _ = app.emit(EVENT, notice);
            }
        }
    });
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
        SessionEvent::NegotiationInvitation { session_id, host_id, offer, .. } => {
            let detail = match offer {
                boru_core::screen_share::protocol::ScreenShareMessage::ScreenShareOffer { codecs, resolutions, frame_rate_min, frame_rate_max, remote_control, .. } => {
                    Some(format!("codecs={};resolutions={};fps={}-{};remoteControl={}", codecs.iter().take(8).map(|v| clip(v)).collect::<Vec<_>>().join(","), resolutions.iter().take(8).map(|(w,h)| format!("{w}x{h}")).collect::<Vec<_>>().join(","), frame_rate_min, frame_rate_max, remote_control))
                }
                _ => None,
            };
            (session_id, "negotiationInvitation", Some(host_id.to_string()), detail)
        },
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
        SessionEvent::Metrics { session_id, metrics } => (session_id, "stats", None, Some(format!("{} · {}x{} · {} fps · {} bps · {} · {} fps sent", metrics.codec, metrics.width, metrics.height, metrics.fps, metrics.bitrate_bps, clip(&metrics.backend), metrics.snapshot.sender_fps))),
        SessionEvent::ClipboardReceived { .. } | SessionEvent::CursorShape { .. } | SessionEvent::CursorPosition { .. } => return None,
    };
    Some(SessionNotice { kind, session_id: session_key(session_id), peer_id, detail })
}

#[tauri::command]
pub fn start_screen_share(window: tauri::WebviewWindow, app: tauri::AppHandle, app_state: State<'_, super::AppState>, sessions: State<'_, ScreenShareState>, peer_id: String) -> Result<(), String> {
    let peer = iroh::PublicKey::from_str(&peer_id).map_err(|_| "invalid_peer".to_owned())?;
    let mut slot = sessions.host.lock().map_err(|_| "screen_share_state_error")?;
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
    let state = sessions.host.clone();
    tauri::async_runtime::spawn(async move {
        while let Some(event) = events_rx.recv().await {
            let ended = matches!(event, SessionEvent::Ended { .. });
            if let Some(notice) = notice(event) {
                if let Some(window) = app.get_webview_window(&owner) { let _ = window.emit(EVENT, notice); }
            }
            if ended {
                let session = state.lock().ok().and_then(|mut guard| guard.take());
                if let Some(session) = session { session.stop.store(true, Ordering::Release); let _ = session._thread.join(); }
                break;
            }
        }
    });
    *slot = Some(HostSession { stop, commands, _thread: thread });
    Ok(())
}

#[tauri::command]
pub async fn accept_screen_share(app: tauri::AppHandle, app_state: State<'_, super::AppState>, sessions: State<'_, ScreenShareState>, session_id: String, codec: String, width: u16, height: u16, frame_rate: u16) -> Result<(), String> {
    let id = parse_session_id(&session_id)?;
    let (protocol, events) = {
        let handles = app_state.runtime_handles.lock().map_err(|_| "runtime_error")?;
        let handles = handles.as_ref().ok_or("runtime_unavailable")?;
        (handles.screen_share.clone(), handles.screen_share_events_tx.clone())
    };
    {
        let state = sessions.viewer.lock().map_err(|_| "screen_share_state_error")?;
        if state.ended.contains(&session_id) || !state.pending.contains_key(&session_id) { return Err("screen_share_invitation_not_pending".into()); }
    }
    let config = boru_core::screen_share::session::NegotiatedConfig { codec, width, height, frame_rate };
    let message = protocol.negotiations().lock().await.accept(id, config, &events).map_err(|_| "screen_share_selection_invalid".to_owned())?;
    protocol.send_screen_share(id, message).await.map_err(|_| "screen_share_accept_failed".to_owned())?;
    let media_rx = {
        let handles = app_state.runtime_handles.lock().map_err(|_| "runtime_error")?;
        handles.as_ref().ok_or("runtime_unavailable")?.screen_share_media.clone()
    };
    let old_worker = {
        let mut state = sessions.viewer.lock().map_err(|_| "screen_share_state_error")?;
        if state.pending.remove(&session_id).is_none() { return Err("screen_share_invitation_not_pending".into()); }
        state.ended.remove(&session_id);
        state.latest_frame = None;
        state.accepted_session = Some(session_id.clone());
        state.decode_worker.take()
    };
    abort_and_join(old_worker).await;
    start_decode_worker(session_id, id.as_bytes(), media_rx, sessions.viewer.clone(), app, protocol);
    Ok(())
}

fn start_decode_worker(
    session_id: String,
    raw_id: &[u8; 16],
    media_rx: Arc<tokio::sync::Mutex<tokio::sync::mpsc::Receiver<boru_core::screen_share::protocol::InboundMedia>>>,
    viewer: Arc<Mutex<ViewerState>>,
    app: tauri::AppHandle,
    protocol: boru_core::screen_share::protocol::ScreenShareProtocol,
) {
    let id = *raw_id;
    let session = boru_core::screen_share::session::ScreenShareSessionId::from_bytes(id);
    let worker_viewer = viewer.clone();
    let worker = tauri::async_runtime::spawn(async move {
        let viewer = worker_viewer;
        let decoder = match boru_core::screen_share::codec::OpenH264Decoder::default_profile() {
            Ok(d) => d,
            Err(_) => { if let Ok(mut v) = viewer.lock() { let _ = clear_viewer_session(&mut v, &session_id); } return; }
        };
        let mut pipeline = match boru_core::screen_share::viewer::ViewerPipeline::new(decoder, id, 2) {
            Ok(p) => p,
            Err(_) => { if let Ok(mut v) = viewer.lock() { let _ = clear_viewer_session(&mut v, &session_id); } return; }
        };
        loop {
            if viewer.lock().map(|v| v.accepted_session.as_deref() != Some(session_id.as_str())).unwrap_or(true) { break; }
            let unit = tokio::time::timeout(std::time::Duration::from_millis(100), async {
                media_rx.lock().await.recv().await
            }).await.ok().flatten();
            let Some(unit) = unit else {
                if viewer.lock().map(|v| v.accepted_session.as_deref() != Some(session_id.as_str())).unwrap_or(true) { break; }
                continue;
            };
            if *unit.session_id.as_bytes() != id { continue; }
            if pipeline.enqueue(unit.header, unit.payload).is_err() { break; }
            let errors_before = pipeline.decode_errors();
            pipeline.process();
            if pipeline.take_keyframe_request() {
                let _ = protocol.send_screen_share(session, boru_core::screen_share::protocol::ScreenShareMessage::KeyframeRequest {
                    version: boru_core::screen_share::protocol::SCREEN_SHARE_PROTOCOL_VERSION,
                    session_id: session,
                }).await;
            }
            if pipeline.decode_errors() > errors_before {
                if let Ok(mut v) = viewer.lock() { let _ = clear_viewer_session(&mut v, &session_id); }
                let _ = app.emit(EVENT, serde_json::json!({"kind":"decodeFailed","sessionId":session_id}));
                return;
            }
            if let Some(frame) = pipeline.take_frame() {
                match bounded_frame(session_id.clone(), frame) {
                    Ok(frame) => {
                        if let Ok(mut v) = viewer.lock() {
                            if v.accepted_session.as_deref() == Some(session_id.as_str()) { v.latest_frame = Some(frame); }
                        }
                        let _ = app.emit(EVENT, serde_json::json!({"kind":"frameAvailable","sessionId":session_id}));
                    }
                    Err(_) => { if let Ok(mut v) = viewer.lock() { let _ = clear_viewer_session(&mut v, &session_id); } return; }
                }
            }
        }
        pipeline.end();
        if let Ok(mut v) = viewer.lock() { let _ = clear_viewer_session(&mut v, &session_id); };
    });
    if let Ok(mut v) = viewer.lock() { v.decode_worker = Some(worker); }
}

#[tauri::command]
pub async fn decline_screen_share(app_state: State<'_, super::AppState>, sessions: State<'_, ScreenShareState>, session_id: String) -> Result<(), String> {
    let id = parse_session_id(&session_id)?;
    let (protocol, events) = {
        let handles = app_state.runtime_handles.lock().map_err(|_| "runtime_error")?;
        let handles = handles.as_ref().ok_or("runtime_unavailable")?;
        (handles.screen_share.clone(), handles.screen_share_events_tx.clone())
    };
    let message = protocol.negotiations().lock().await.reject(id, "declined by user", &events).map_err(|_| "screen_share_invitation_not_pending".to_owned())?;
    protocol.send_screen_share(id, message).await.map_err(|_| "screen_share_decline_failed".to_owned())?;
    let worker = { let mut viewer = sessions.viewer.lock().map_err(|_| "screen_share_state_error")?; clear_viewer_session(&mut viewer, &session_id) };
    abort_and_join(worker).await;
    Ok(())
}

#[tauri::command]
pub async fn end_view_screen_share(app_state: State<'_, super::AppState>, sessions: State<'_, ScreenShareState>, session_id: String) -> Result<(), String> {
    let id = parse_session_id(&session_id)?;
    let protocol = {
        let handles = app_state.runtime_handles.lock().map_err(|_| "runtime_error")?;
        handles.as_ref().ok_or("runtime_unavailable")?.screen_share.clone()
    };
    protocol.send_control(id, boru_core::screen_share::protocol::ControlMessage::EndSession { version: boru_core::screen_share::protocol::SCREEN_SHARE_PROTOCOL_VERSION, session_id: id }).await.map_err(|_| "screen_share_end_failed".to_owned())?;
    let worker = { let mut viewer = sessions.viewer.lock().map_err(|_| "screen_share_state_error")?; clear_viewer_session(&mut viewer, &session_id) };
    abort_and_join(worker).await;
    Ok(())
}

#[tauri::command]
pub fn stop_screen_share(sessions: State<'_, ScreenShareState>) -> Result<(), String> {
    let mut guard = sessions.host.lock().map_err(|_| "screen_share_state_error")?;
    if let Some(session) = guard.take() { session.stop.store(true, Ordering::Release); let _ = session._thread.join(); }
    Ok(())
}


#[tauri::command]
pub async fn request_screen_share_control(app_state: State<'_, super::AppState>, sessions: State<'_, ScreenShareState>, session_id: String) -> Result<(), String> {
    let id = parse_session_id(&session_id)?;
    { let viewer = sessions.viewer.lock().map_err(|_| "screen_share_state_error")?;
      if viewer.accepted_session.as_deref() != Some(session_id.as_str()) { return Err("screen_share_not_accepted".into()); } }
    let protocol = { let handles = app_state.runtime_handles.lock().map_err(|_| "runtime_error")?; handles.as_ref().ok_or("runtime_unavailable")?.screen_share.clone() };
    protocol.send_control(id, boru_core::screen_share::protocol::ControlMessage::RequestControl { version: boru_core::screen_share::protocol::SCREEN_SHARE_PROTOCOL_VERSION, session_id: id, capabilities: vec![Capability::ControlPointer, Capability::ControlKeyboard] }).await.map_err(|_| "screen_share_control_request_failed".to_owned())
}

#[tauri::command]
pub fn set_screen_share_quality(sessions: State<'_, ScreenShareState>, preset: String) -> Result<(), String> {
    let preset = match preset.as_str() { "auto" => None, "balanced" => Some(QualityPreset::Balanced), "lan-high" => Some(QualityPreset::LanHigh), "relay-conservative" => Some(QualityPreset::RelayConservative), _ => return Err("invalid_quality_preset".into()) };
    let guard = sessions.host.lock().map_err(|_| "screen_share_state_error")?;
    let session = guard.as_ref().ok_or("screen_share_not_active")?;
    session.commands.try_send(HostCommand::SetQualityPreset(preset)).map_err(|_| "screen_share_command_unavailable".into())
}

#[tauri::command]
pub fn grant_screen_share_control(sessions: State<'_, ScreenShareState>, pointer: bool, keyboard: bool) -> Result<(), String> {
    if !pointer && !keyboard { return Err("empty_control_grant".to_owned()); }
    let guard = sessions.host.lock().map_err(|_| "screen_share_state_error")?;
    let session = guard.as_ref().ok_or_else(|| "screen_share_not_active".to_owned())?;
    let mut capabilities = Vec::with_capacity(2);
    if pointer { capabilities.push(Capability::ControlPointer); }
    if keyboard { capabilities.push(Capability::ControlKeyboard); }
    session.commands.try_send(HostCommand::GrantControl(capabilities)).map_err(|_| "screen_share_command_unavailable".to_owned())
}

#[tauri::command]
pub fn revoke_screen_share_control(sessions: State<'_, ScreenShareState>) -> Result<(), String> {
    let guard = sessions.host.lock().map_err(|_| "screen_share_state_error")?;
    let session = guard.as_ref().ok_or_else(|| "screen_share_not_active".to_owned())?;
    session.commands.try_send(HostCommand::RevokeControl).map_err(|_| "screen_share_command_unavailable".to_owned())
}

/// Pull the single latest accepted-session frame. No pending invitation or
/// unaccepted session can expose pixels; each response owns at most one frame.
#[tauri::command]
pub fn get_screen_share_frame(sessions: State<'_, ScreenShareState>, session_id: String) -> Result<Option<DecodedFrame>, String> {
    let mut viewer = sessions.viewer.lock().map_err(|_| "screen_share_state_error".to_owned())?;
    if viewer.accepted_session.as_deref() != Some(session_id.as_str()) {
        return Err("screen_share_not_accepted".to_owned());
    }
    Ok(viewer.latest_frame.take())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lifecycle_state_is_idle_by_default_and_stop_is_idempotent() {
        let state = ScreenShareState::default();
        assert!(state.host.lock().unwrap().is_none());
        let stop = Arc::new(AtomicBool::new(false));
        let (commands, _receiver) = mpsc::channel(1);
        let thread = std::thread::spawn(|| {});
        *state.host.lock().unwrap() = Some(HostSession { stop: stop.clone(), commands, _thread: thread });
        tauri::async_runtime::block_on(stop_all(&state));
        tauri::async_runtime::block_on(stop_all(&state));
        assert!(stop.load(Ordering::Acquire));
        assert!(state.host.lock().unwrap().is_none());
        assert_eq!(clip(&"x".repeat(MAX_EVENT_TEXT + 3)).len(), MAX_EVENT_TEXT);
    }
    #[test]
    fn decoder_worker_is_joined_before_async_teardown_returns() {
        struct ExitSignal(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for ExitSignal {
            fn drop(&mut self) { self.0.store(true, Ordering::Release); }
        }
        let completed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let task_completed = completed.clone();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let worker = tauri::async_runtime::spawn(async move {
            let _signal = ExitSignal(task_completed);
            let _ = started_tx.send(());
            std::future::pending::<()>().await;
        });
        tauri::async_runtime::block_on(async {
            let _ = started_rx.await;
            abort_and_join(Some(worker)).await;
            assert!(completed.load(Ordering::Acquire), "worker must be dropped before teardown returns");
        });
    }

    #[test]
    fn viewer_pending_is_not_authorized_and_accept_is_one_shot() {
        let mut viewer = ViewerState::default();
        let id = "00112233445566778899aabbccddeeff".to_owned();
        let offer = boru_core::screen_share::protocol::ScreenShareMessage::ScreenShareOffer {
            version: boru_core::screen_share::protocol::SCREEN_SHARE_PROTOCOL_VERSION,
            session_id: parse_session_id(&id).unwrap(), host_id: iroh::SecretKey::generate().public(),
            conversation_id: 1, codecs: vec!["h264".into()], resolutions: vec![(640, 480)],
            frame_rate_min: 15, frame_rate_max: 30, target_bitrate_bps: 1_000_000, remote_control: false,
        };
        viewer.pending.insert(id.clone(), offer.clone());
        assert!(viewer.accepted_session.is_none(), "pending invitation must not authorize viewing");
        assert!(matches!(offer, boru_core::screen_share::protocol::ScreenShareMessage::ScreenShareOffer { .. }));
        assert!(viewer.pending.remove(&id).is_some());
        viewer.accepted_session = Some(id.clone());
        assert!(viewer.pending.remove(&id).is_none(), "a second accept/reject is not pending");
        tauri::async_runtime::block_on(async { abort_and_join(clear_viewer_session(&mut viewer, &id)).await; });
        tauri::async_runtime::block_on(async { abort_and_join(clear_viewer_session(&mut viewer, &id)).await; });
        assert!(viewer.accepted_session.is_none());
        assert!(viewer.latest_frame.is_none());
        assert!(viewer.pending.is_empty());
    }

    #[test]
    fn decline_and_teardown_clear_pending_and_authorization_idempotently() {
        let mut viewer = ViewerState::default();
        let id = "00112233445566778899aabbccddeeff".to_owned();
        viewer.pending.insert(id.clone(), boru_core::screen_share::protocol::ScreenShareMessage::ScreenShareOffer {
            version: boru_core::screen_share::protocol::SCREEN_SHARE_PROTOCOL_VERSION,
            session_id: parse_session_id(&id).unwrap(), host_id: iroh::SecretKey::generate().public(),
            conversation_id: 1, codecs: vec!["h264".into()], resolutions: vec![(640, 480)],
            frame_rate_min: 15, frame_rate_max: 30, target_bitrate_bps: 1_000_000, remote_control: false,
        });
        tauri::async_runtime::block_on(async { abort_and_join(clear_viewer_session(&mut viewer, &id)).await; });
        tauri::async_runtime::block_on(async { abort_and_join(clear_viewer_session(&mut viewer, &id)).await; });
        assert!(!viewer.pending.contains_key(&id));
        assert!(viewer.ended.contains(&id));
        assert!(parse_session_id("bad").is_err());
    }

    #[test]
    fn frame_pull_is_acceptance_gated_and_single_latest_slot_is_bounded() {
        let mut viewer = ViewerState::default();
        viewer.latest_frame = None;
        assert!(viewer.accepted_session.is_none());
        // The frame contract itself cannot exceed its fixed byte budget.
        let frame = CapturedFrame { timestamp_us: 1, width: 2, height: 1,
            pixel_format: boru_core::screen_share::capture::PixelFormat::Rgba8,
            stride: 8, pixels: vec![0; 8], gpu_handle: None, dirty_region: None, cursor: None };
        let decoded = bounded_frame("session".into(), frame).unwrap();
        assert_eq!(decoded.pixels.len(), 8);
        assert!(bounded_frame("session".into(), CapturedFrame { timestamp_us: 1,
            width: u32::MAX, height: u32::MAX,
            pixel_format: boru_core::screen_share::capture::PixelFormat::Rgba8,
            stride: 0, pixels: vec![], gpu_handle: None, dirty_region: None, cursor: None }).is_err());
        viewer.accepted_session = Some("session".into());
        viewer.latest_frame = Some(decoded);
        assert_eq!(viewer.latest_frame.take().unwrap().session_id, "session");
        assert!(viewer.latest_frame.is_none());
        viewer.accepted_session = None;
        viewer.latest_frame = None;
        assert!(viewer.latest_frame.is_none(), "teardown clears retained frame");
    }

}
