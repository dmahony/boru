import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type CallKind = "Voice" | "Video";
type CallEvent = { kind: "incoming" | "outgoingRinging" | "connecting" | "active" | "mediaStateChanged" | "ended" | "failed"; callId?: string | null; peerId?: string; callKind?: CallKind; audioMuted?: boolean; videoEnabled?: boolean; reason?: string };
type ActiveCall = { callId: string; peerId: string; callKind: CallKind; audioMuted: boolean; videoEnabled: boolean };
type State = { incoming: CallEvent | null; outgoing: { callId: string; peerId: string; callKind: CallKind } | null; active: ActiveCall | null; status: string; error: string };
const initial: State = { incoming: null, outgoing: null, active: null, status: "", error: "" };

export function formatCallError(cause: unknown, operation = "Call") {
  const detail = typeof cause === "string" ? cause : cause instanceof Error ? cause.message : String(cause);
  const text = detail.toLowerCase();
  if (/permission|denied|notallowed|access is denied/.test(text)) return `${operation} needs microphone/camera permission. Allow access for Boru in your system privacy settings, then try again.`;
  if (/suspend|notreadable|busy|in use|temporarily unavailable/.test(text)) return `${operation} cannot use the media device right now. Close other apps using the microphone/camera, reconnect the device, then try again.`;
  if (/notfound|no camera|no device|device not found|unavailable/.test(text)) return `${operation} cannot find a usable microphone/camera. Connect or enable a device in system settings, then try again.`;
  return `${operation} failed. Check microphone/camera permissions and device availability, then try again.`;
}

export function reduceCallState(state: State, event: CallEvent): State {
  if (event.kind === "incoming") return { ...state, incoming: event, outgoing: null, status: "Incoming call", error: "" };
  if (event.kind === "outgoingRinging" && event.callId) return { ...state, incoming: null, outgoing: { callId: event.callId, peerId: event.peerId ?? "", callKind: state.outgoing && state.outgoing.callId === event.callId ? state.outgoing.callKind : "Voice" }, status: "Ringing…", error: "" };
  if (event.kind === "connecting" && (state.active?.callId === event.callId || state.incoming?.callId === event.callId || state.outgoing?.callId === event.callId)) return { ...state, status: "Connecting…" };
  if (event.kind === "active" && event.callId) return { ...state, incoming: null, outgoing: null, active: { callId: event.callId, peerId: event.peerId ?? "", callKind: event.callKind ?? "Voice", audioMuted: false, videoEnabled: false }, status: "Call active", error: "" };
  if (event.kind === "mediaStateChanged") return state;
  if (event.kind === "failed" && !event.callId) return { ...state, error: event.reason || "Call action failed" };
  if ((event.kind === "ended" || event.kind === "failed") && (state.active?.callId === event.callId || state.incoming?.callId === event.callId || state.outgoing?.callId === event.callId)) return { ...initial, status: event.kind === "ended" ? "Call ended" : "Call failed", error: event.kind === "failed" ? (/device|permission|audio|camera|microphone|media/i.test(event.reason ?? "") ? formatCallError(event.reason, "Call") : (event.reason || "Call could not be established")) : "" };
  return state;
}

export function CallsPanel() {
  const [state, setState] = useState(initial);
  const [peerId, setPeerId] = useState("");
  const [kind, setKind] = useState<CallKind>("Voice");
  const [busy, setBusy] = useState(false);
  const [muted, setMuted] = useState(false);
  const [deafened, setDeafened] = useState(false);
  const [cameraEnabled, setCameraEnabled] = useState(false);
  const inFlight = useRef(false);
  useEffect(() => {
    let live = true;
    const poll = async () => {
      if (inFlight.current) return;
      inFlight.current = true;
      try { const event = await invoke<CallEvent | null>("poll_call_event"); if (live && event) { setState(current => reduceCallState(current, event)); if (event.kind === "ended" || event.kind === "failed") { setMuted(false); setDeafened(false); setCameraEnabled(false); } } }
      catch (cause) { if (live) setState(current => ({ ...current, error: formatCallError(cause, "Call status") })); }
      finally { inFlight.current = false; }
    };
    void poll();
    const timer = window.setInterval(() => void poll(), 300);
    return () => { live = false; window.clearInterval(timer); };
  }, []);
  async function action(name: string, request: object): Promise<boolean> {
    setBusy(true); setState(current => ({ ...current, error: "" }));
    try { await invoke(name, { request }); return true; }
    catch (cause) { setState(current => ({ ...current, error: formatCallError(cause, "Call action") })); return false; }
    finally { setBusy(false); }
  }
  async function start() {
    setBusy(true); setState(current => ({ ...current, error: "" }));
    try { const result = await invoke<{ callId: string }>("start_call", { request: { peerId: peerId.trim(), kind } }); setState(current => ({ ...current, outgoing: { callId: result.callId, peerId: peerId.trim(), callKind: kind }, status: "Starting call…" })); }
    catch (cause) { setState(current => ({ ...current, outgoing: null, active: null, incoming: null, status: "", error: formatCallError(cause, "Call") })); }
    finally { setBusy(false); }
  }
  const callId = state.active?.callId ?? state.incoming?.callId ?? state.outgoing?.callId;
  return <section className="calls-panel" aria-label="Voice and video calls"><h2>Calls</h2>
    {!callId && <div className="call-start"><label>Peer identity <input aria-label="Peer identity" value={peerId} onChange={event => setPeerId(event.target.value)} placeholder="Paste a friend's endpoint ID" /></label><label>Call type <select value={kind} onChange={event => setKind(event.target.value as CallKind)}><option value="Voice">Voice</option><option value="Video">Video</option></select></label><button disabled={busy || !peerId.trim()} onClick={() => void start()}>Start call</button></div>}
    {state.incoming && <div role="group" aria-label="Incoming call"><p>Incoming {state.incoming.callKind === "Video" ? "video" : "voice"} call from {state.incoming.peerId}</p><button disabled={busy} onClick={() => void action("accept_call", { callId: state.incoming!.callId })}>Accept</button><button disabled={busy} onClick={() => void action("reject_call", { callId: state.incoming!.callId })}>Reject</button></div>}
    {state.outgoing && !state.active && <div><p role="status">{state.status || "Ringing…"} · {state.outgoing.callKind}</p><button disabled={busy} onClick={() => void action("stop_call", { callId: state.outgoing!.callId })}>Cancel call</button></div>}
    {state.active && <div className="call-controls"><span role="status">{state.status} · {state.active.callKind} with {state.active.peerId}</span><button disabled={busy} onClick={() => void action("set_call_muted", { callId, enabled: !muted }).then(ok => { if (ok) setMuted(value => !value); })}>{muted ? "Unmute" : "Mute"}</button><button disabled={busy} onClick={() => void action("set_call_deafened", { callId, enabled: !deafened }).then(ok => { if (ok) setDeafened(value => !value); })}>{deafened ? "Undeafen" : "Deafen"}</button>{state.active.callKind === "Video" && <button disabled={busy} onClick={() => void action("set_call_camera", { callId, enabled: !cameraEnabled }).then(ok => { if (ok) setCameraEnabled(value => !value); })}>{cameraEnabled ? "Disable camera" : "Enable camera"}</button>}<button disabled={busy} onClick={() => void action("stop_call", { callId })}>End call</button></div>}
    {state.status && !state.active && !state.incoming && !state.outgoing && <p role="status">{state.status}</p>}{state.error && <p className="error" role="alert">{state.error}</p>}
  </section>;
}
