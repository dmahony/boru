import React, { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { ContactDto } from "./contract";

type Notice = { kind: string; sessionId: string; peerId?: string | null; detail?: string | null };
type Frame = { sessionId: string; width: number; height: number; stride: number; pixels: number[] };
const CHANNEL = "boru://screen-share-session";

export function ScreenSharePanel() {
  const [contacts, setContacts] = useState<ContactDto[]>([]), [peer, setPeer] = useState("");
  const [notices, setNotices] = useState<Notice[]>([]), [frames, setFrames] = useState<Record<string, Frame>>({});
  const [error, setError] = useState(""); const [busy, setBusy] = useState(false);
  const [quality, setQuality] = useState("balanced");
  const [selection, setSelection] = useState<Record<string, string>>({});
  const canvasRefs = useRef(new Map<string, HTMLCanvasElement>());
  const active = [...notices].reverse().find((n: Notice) => n.kind === "accepted" || n.kind === "controlRequest" || n.kind === "frameAvailable");
  useEffect(() => {
    let alive = true; let unlisten: UnlistenFn | undefined;
    void invoke<ContactDto[]>("get_contacts").then(value => { if (alive) setContacts(value.filter(c => c.status === "accepted")); }).catch(() => { if (alive) setError("Could not load contacts."); });
    void listen<Notice>(CHANNEL, event => {
      const notice = event.payload; if (!alive) return;
      setNotices(old => notice.kind === "frameAvailable" ? old : [...old.filter(n => n.sessionId !== notice.sessionId), notice]);
      if (["ended", "rejected", "decodeFailed"].includes(notice.kind)) setFrames(old => { const next = { ...old }; delete next[notice.sessionId]; return next; });
      if (notice.kind === "frameAvailable") void invoke<Frame | null>("get_screen_share_frame", { sessionId: notice.sessionId }).then(frame => { if (alive && frame) setFrames(old => ({ ...old, [frame.sessionId]: frame })); }).catch(() => { if (alive) setError("The received screen could not be decoded."); });
    }).then(fn => { if (alive) unlisten = fn; else fn(); }).catch(() => { if (alive) setError("Could not listen for screen-share sessions."); });
    return () => { alive = false; unlisten?.(); canvasRefs.current.clear(); };
  }, []);
  useEffect(() => { for (const frame of Object.values(frames)) { const canvas = canvasRefs.current.get(frame.sessionId); if (!canvas) continue; canvas.width = frame.width; canvas.height = frame.height; const ctx = canvas.getContext("2d"); if (ctx) ctx.putImageData(new ImageData(new Uint8ClampedArray(frame.pixels), frame.width, frame.height), 0, 0); } }, [frames]);
  async function run(action: string, args?: Record<string, unknown>) { setBusy(true); setError(""); try { await invoke(action, args); if (action === "stop_screen_share") { setNotices([]); setFrames({}); } else if (action === "end_view_screen_share" && typeof args?.sessionId === "string") setFrames(old => { const next = { ...old }; delete next[args.sessionId as string]; return next; }); } catch (cause) { setError(String(cause)); } finally { setBusy(false); } }
  const pending = notices.filter(n => n.kind === "negotiationInvitation");
  return <section className="screen-share" aria-label="Screen sharing"><h2>Screen sharing</h2><label>Sender quality <select value={quality} onChange={e => { setQuality(e.target.value); void run("set_screen_share_quality", { preset: e.target.value }); }}><option value="auto">Auto</option><option value="balanced">Balanced</option><option value="lan-high">LAN high</option><option value="relay-conservative">Relay conservative</option></select></label>
    <form onSubmit={event => { event.preventDefault(); if (peer) void run("start_screen_share", { peerId: peer }); }}><label>Share with contact <select value={peer} onChange={e => setPeer(e.target.value)}><option value="">Choose a trusted contact</option>{contacts.map(c => <option key={c.id} value={c.id}>{c.display_name} ({c.id})</option>)}</select></label><button disabled={!peer || busy}>Start sharing</button></form>
    {notices.some(n => ["invitation", "accepted", "controlRequest", "controlChanged", "frameAvailable"].includes(n.kind)) && <div role="status">{active ? `Active session with ${active.peerId ?? "peer"}` : "Screen-share session pending"}</div>}
    {pending.map(n => { const resolutions = (n.detail?.match(/resolutions=([^;]+)/)?.[1] ?? "640x480").split(",").filter(Boolean); const chosen = selection[n.sessionId] ?? resolutions[0]; const [w,h] = chosen.split("x").map(Number); return <article key={n.sessionId}><p>Incoming screen-share request from {n.peerId}</p><label>Requested quality <select value={chosen} onChange={e => setSelection(old => ({ ...old, [n.sessionId]: e.target.value }))}>{resolutions.map(r => <option key={r}>{r}</option>)}</select></label><button disabled={busy} onClick={() => void run("accept_screen_share", { sessionId: n.sessionId, codec: "openh264", width: w, height: h, frameRate: 30 })}>Accept viewing</button><button disabled={busy} onClick={() => void run("decline_screen_share", { sessionId: n.sessionId })}>Decline</button></article>; })}
    {Object.values(frames).map(frame => <article key={frame.sessionId}><h3>Live screen · {frame.width}×{frame.height}</h3><canvas aria-label="Received screen frame" ref={node => { if (node) canvasRefs.current.set(frame.sessionId, node); else canvasRefs.current.delete(frame.sessionId); }} /><button disabled={busy} onClick={() => void run("request_screen_share_control", { sessionId: frame.sessionId })}>Request remote control</button><button disabled={busy} onClick={() => void run("end_view_screen_share", { sessionId: frame.sessionId })}>End viewing</button></article>)}
    {active && <p>Session stats · {active.detail ?? "Waiting for metrics"}</p>}
    {notices.filter(n => n.kind === "controlRequest").map(n => <article key={`control-${n.sessionId}`}><p>{n.peerId} requests remote control. Viewing does not grant control.</p><button disabled={busy} onClick={() => void run("grant_screen_share_control", { pointer: true, keyboard: true })}>Approve control</button><button disabled={busy} onClick={() => void run("revoke_screen_share_control")}>Deny / revoke control</button><strong>Control is active only after the host explicitly approves.</strong></article>)}
    <button disabled={busy} onClick={() => void run("stop_screen_share")}>Stop sharing</button>
    {error && <p role="alert">{error}</p>}{notices.some(n => n.kind === "decodeFailed") && <p role="alert">Screen decoding failed.</p>}{notices.some(n => n.kind === "ended") && <p role="status">Screen-share session ended.</p>}
  </section>;
}