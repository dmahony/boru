import React, { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { AppSnapshotDto, MessageDto, RoomDto } from "./contract";
import { selectConversations, type ConversationRow } from "./conversation-selector";
import { createRoot } from "react-dom/client";
import { appSubscriptions, type SnapshotState } from "./subscriptions";
import { DialogGallery } from "./dialogs";
import { Toaster } from "./components/ui";
import { BoruErrorBoundary, ErrorToast } from "./errors";
import { MediaTransferError, readMediaBlob, saveMediaDownload, uploadMedia } from "./media-client";
import { runRealMediaBenchmark } from "./media-benchmark";
import { defaultUiPreferences, loadUiPreferences, saveUiPreferences, type UiPreferences } from "./uiPreferences";
import { HomeDashboard } from "./HomeDashboard";
import { PrivacyInformation } from "./privacy-onboarding";
import { t } from "./i18n";
import "./style.css";

type DesktopPreferences = { theme: "light" | "dark" | "amoled"; font_size: number; scale: number; accent: string | null; sound_enabled: boolean; show_presence_indicator: boolean; typing_indicators_enabled: boolean; share_direct_addresses: boolean; keep_running: boolean; notification_policy: "all" | "mentions_only" | "muted"; restart_required: string[] };
const defaultPreferences: DesktopPreferences = { theme: "dark", font_size: 16, scale: 100, accent: null, sound_enabled: true, show_presence_indicator: true, typing_indicators_enabled: true, share_direct_addresses: false, keep_running: false, notification_policy: "all", restart_required: ["Keep network host running after window close"] };
export function AppearanceSettings() {
  const [preferences, setPreferences] = useState(defaultPreferences);
  const [ready, setReady] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => { void invoke<{ preferences: DesktopPreferences }>("get_settings").then(result => { setPreferences({ ...defaultPreferences, ...result.preferences, restart_required: result.preferences.restart_required ?? defaultPreferences.restart_required }); setReady(true); }).catch(cause => { setError(String(cause)); setReady(true); }); }, []);
  useEffect(() => {
    const root = document.documentElement;
    root.dataset.theme = preferences.theme;
    root.style.setProperty("--user-font-size", `${preferences.font_size}px`);
    root.style.setProperty("--user-scale", String(preferences.scale / 100));
    root.style.setProperty("--user-accent", preferences.accent || "#79d6bd");
  }, [preferences]);
  const writeQueue = useRef<Promise<unknown>>(Promise.resolve());
  async function update(next: DesktopPreferences) {
    setPreferences(next);
    const write = writeQueue.current.then(() => invoke("update_settings", { preferences: next }));
    writeQueue.current = write.catch(() => {});
    try { await write; setError(""); }
    catch (cause) { setError(String(cause)); }
  }
  return <section className="appearance-settings" aria-label="Appearance settings"><h2>Appearance</h2>
    {!ready ? <p>Loading saved preferences…</p> : <div className="settings-controls">
      <label>Theme <select value={preferences.theme} onChange={event => void update({ ...preferences, theme: event.target.value as DesktopPreferences["theme"] })}><option value="light">Light</option><option value="dark">Dark</option><option value="amoled">AMOLED</option></select></label>
      <label>Font size <input type="range" min="12" max="24" value={preferences.font_size} onChange={event => void update({ ...preferences, font_size: Number(event.target.value) })} /> {preferences.font_size}px</label>
      <label>Scale <input type="range" min="80" max="140" step="5" value={preferences.scale} onChange={event => void update({ ...preferences, scale: Number(event.target.value) })} /> {preferences.scale}%</label>
      <label>Accent <input type="color" value={preferences.accent || "#79d6bd"} onChange={event => void update({ ...preferences, accent: event.target.value })} /></label>
      <h3>Notifications & privacy</h3>
      <label>Notification policy <select value={preferences.notification_policy} onChange={event => void update({ ...preferences, notification_policy: event.target.value as DesktopPreferences["notification_policy"] })}><option value="all">All messages</option><option value="mentions_only">Mentions only</option><option value="muted">Muted</option></select></label>
      <label><input type="checkbox" checked={preferences.sound_enabled} onChange={event => void update({ ...preferences, sound_enabled: event.target.checked })} /> Notification sounds</label>
      <label><input type="checkbox" checked={preferences.show_presence_indicator} onChange={event => void update({ ...preferences, show_presence_indicator: event.target.checked })} /> Show presence indicator</label>
      <label><input type="checkbox" checked={preferences.typing_indicators_enabled} onChange={event => void update({ ...preferences, typing_indicators_enabled: event.target.checked })} /> Send typing indicators</label>
      <label><input type="checkbox" checked={preferences.share_direct_addresses} onChange={event => void update({ ...preferences, share_direct_addresses: event.target.checked })} /> Share direct addresses in invitations</label>
      <PreferenceTogglesMount />
      <h3>Network</h3>
      <label><input type="checkbox" checked={preferences.keep_running} onChange={event => void update({ ...preferences, keep_running: event.target.checked })} /> Keep network host running after closing the window <small>(restart required)</small></label>
      <p role="note">Restart-required options: {preferences.restart_required.join(", ")}. Command-line and environment overrides take precedence over saved preferences.</p>
    </div>}{error && <p className="error" role="alert">Settings save failed: {error}</p>}<p>Appearance changes apply immediately. Network and identity settings are managed by the existing Boru configuration; changes requiring restart are shown in their respective controls.</p>
  </section>;
}

export function PreferenceTogglesMount() {
  const [preferences, setPreferences] = useState<UiPreferences>(defaultUiPreferences);
  const [ready, setReady] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => { let live = true; void loadUiPreferences().then(value => { if (live) { setPreferences(value); setReady(true); } }); return () => { live = false; }; }, []);
  async function update(changes: Partial<UiPreferences>) { const next = { ...preferences, ...changes }; setPreferences(next); try { await saveUiPreferences(next); setError(""); } catch (cause) { setError(String(cause)); } }
  return <section aria-label="Conversation and window preferences"><h3>Startup & window</h3>{!ready ? <p>Loading saved preferences…</p> : <>
    <label><input type="checkbox" checked={preferences.rememberWindowGeometry} onChange={event => void update({ rememberWindowGeometry: event.target.checked })} /> Remember window size and position</label>
    <label><input type="checkbox" checked={preferences.reopenLastConversation} onChange={event => void update({ reopenLastConversation: event.target.checked })} /> Reopen last conversation on launch</label>
  </>}{error && <p className="error" role="alert">Preferences save failed: {error}</p>}</section>;
}

type MediaItem = { handle: string; contentType: string; size: number; name: string; progress?: { done: number; total: number }; error?: string; busy?: boolean; previewUrl?: string };

type CallEvent = { kind: string; callId?: string; peerId?: string; callKind?: "Voice" | "Video"; audioMuted?: boolean; videoEnabled?: boolean; reason?: string };
function CallsPanel() {
  const [peerId, setPeerId] = useState("");
  const [callId, setCallId] = useState("");
  const [incoming, setIncoming] = useState<CallEvent | null>(null);
  const [kind, setKind] = useState<"Voice" | "Video">("Voice");
  const [muted, setMuted] = useState(false);
  const [deafened, setDeafened] = useState(false);
  const [error, setError] = useState("");
  const [status, setStatus] = useState("");
  useEffect(() => {
    let live = true;
    const poll = async () => {
      try {
        const event = await invoke<CallEvent | null>("poll_call_event");
        if (!live || !event) return;
        if (event.kind === "incoming") { setIncoming(event); setStatus("Incoming call"); }
        else if (event.kind === "active") { setIncoming(null); setCallId(event.callId ?? ""); setKind(event.callKind ?? "Voice"); setStatus("Call active"); }
        else if (event.kind === "ended" || event.kind === "failed") { setCallId(""); setIncoming(null); setStatus(event.kind === "ended" ? "Call ended" : "Call failed"); if (event.reason) setError(event.reason); }
        else if (event.kind === "outgoingRinging" || event.kind === "connecting") setStatus(event.kind === "connecting" ? "Connecting…" : "Ringing…");
      } catch { /* no identity/runtime yet; retry on the next low-rate poll */ }
    };
    const timer = window.setInterval(() => void poll(), 900);
    return () => { live = false; window.clearInterval(timer); };
  }, []);
  async function act(command: string, request: object) { setError(""); try { await invoke(command, { request }); } catch (cause) { setError(`Call action failed: ${String(cause)}`); } }
  async function start() { if (!peerId.trim()) return; setError(""); try { const result = await invoke<{ callId: string }>("start_call", { request: { peerId: peerId.trim(), kind } }); setCallId(result.callId); setStatus("Ringing…"); } catch (cause) { setError(`Call could not start. Check OS microphone/camera permission and device availability. ${String(cause)}`); } }
  return <section className="calls-panel" aria-label="Voice and video calls"><h2>Calls</h2>
    {!callId && !incoming && <div className="call-start"><label>Peer identity <input aria-label="Peer identity" value={peerId} onChange={event => setPeerId(event.target.value)} placeholder="Paste a friend's endpoint ID" /></label><label>Call type <select value={kind} onChange={event => setKind(event.target.value as "Voice" | "Video")}><option value="Voice">Voice</option><option value="Video">Video</option></select></label><button disabled={!peerId.trim()} onClick={() => void start()}>Start call</button></div>}
    {incoming && <div role="alert"><p>Incoming {incoming.callKind === "Video" ? "video" : "voice"} call from {incoming.peerId}</p><button onClick={() => { if (incoming.callId) void act("accept_call", { callId: incoming.callId }); }}>Accept</button><button onClick={() => { if (incoming.callId) void act("reject_call", { callId: incoming.callId }); setIncoming(null); }}>Reject</button></div>}
    {callId && <div className="call-controls"><span role="status">{status || "Call in progress"} · {kind}</span><button onClick={() => { const next = !muted; setMuted(next); void act("set_call_muted", { callId, enabled: next }); }}>{muted ? "Unmute" : "Mute"}</button><button onClick={() => { const next = !deafened; setDeafened(next); void act("set_call_deafened", { callId, enabled: next }); }}>{deafened ? "Undeafen" : "Deafen"}</button>{kind === "Video" && <button onClick={() => void act("set_call_camera", { callId, enabled: true })}>Enable camera</button>}<button onClick={() => { void act("stop_call", { callId }); setCallId(""); setStatus("Call ended"); }}>End call</button></div>}
    {status && !callId && !incoming && <p role="status">{status}</p>}{error && <p className="error" role="alert">{error}</p>}
  </section>;
}
function errorText(cause: unknown): string {
  return cause instanceof MediaTransferError ? `${cause.code}: ${cause.message}` : cause instanceof DOMException && cause.name === "AbortError" ? "Transfer cancelled" : String(cause);
}
function MediaPanel() {
  const input = useRef<HTMLInputElement>(null);
  const [items, setItems] = useState<MediaItem[]>([]);
  const [handleInput, setHandleInput] = useState("");
  const [typeInput, setTypeInput] = useState("image/png");
  const [sizeInput, setSizeInput] = useState("0");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const cancel = useRef<AbortController | null>(null);
  const objectUrls = useRef(new Set<string>());
  useEffect(() => () => { for (const url of objectUrls.current) URL.revokeObjectURL(url); }, []);
  function update(handle: string, changes: Partial<MediaItem>) { setItems(current => current.map(item => item.handle === handle ? { ...item, ...changes } : item)); }
  function addItem(item: MediaItem) { setItems(current => [item, ...current.filter(existing => existing.handle !== item.handle)]); }
  async function selectFile(file?: File) {
    if (!file) return;
    setError(""); setBusy(true);
    const controller = new AbortController(); cancel.current = controller;
    try {
      const result = await uploadMedia(file, () => {}, controller.signal);
      addItem({ handle: result.handle, name: file.name, size: result.size, contentType: file.type });
    } catch (cause) { setError(errorText(cause)); }
    finally { setBusy(false); cancel.current = null; }
  }
  function addHandle(event: React.FormEvent) {
    event.preventDefault();
    const handle = handleInput.trim();
    if (!handle) return;
    addItem({ handle, name: `${handle.slice(0, 12)}.bin`, contentType: typeInput.trim() || "application/octet-stream", size: Math.max(0, Number(sizeInput) || 0) });
    setHandleInput("");
  }
  async function run(item: MediaItem, action: "preview" | "download") {
    if (item.busy || items.some(candidate => candidate.busy)) return;
    const controller = new AbortController(); cancel.current = controller;
    update(item.handle, { busy: true, error: undefined, progress: { done: 0, total: item.size } });
    const progress = ({ transferredBytes, totalBytes }: { transferredBytes: number; totalBytes: number }) => update(item.handle, { progress: { done: transferredBytes, total: totalBytes || item.size } });
    try {
      if (action === "preview") {
        const blob = await readMediaBlob(item.handle, item.contentType, progress, controller.signal);
        const url = URL.createObjectURL(blob);
        const previous = items.find(candidate => candidate.handle === item.handle)?.previewUrl;
        if (previous) { URL.revokeObjectURL(previous); objectUrls.current.delete(previous); }
        objectUrls.current.add(url);
        update(item.handle, { previewUrl: url, size: blob.size });
      } else await saveMediaDownload(item.handle, item.name, item.contentType, progress, controller.signal);
    } catch (cause) { update(item.handle, { error: errorText(cause) }); }
    finally { update(item.handle, { busy: false }); cancel.current = null; }
  }
  return <section className="media-panel" aria-label="Media transfer" aria-labelledby="media-transfer-heading">
    <h2 id="media-transfer-heading">Media transfer</h2>
    <p>Upload media or open an opaque handle to preview and download it.</p>
    <input ref={input} hidden type="file" accept="image/*,video/*,audio/*" onChange={event => { void selectFile(event.currentTarget.files?.[0]); event.currentTarget.value = ""; }} />
    <button disabled={busy} onClick={() => input.current?.click()}>Choose media</button>
    <form className="handle-form" onSubmit={addHandle}>
      <input aria-label="Opaque media handle" placeholder="Paste media handle" value={handleInput} onChange={event => setHandleInput(event.target.value)} />
      <input aria-label="Media type" value={typeInput} onChange={event => setTypeInput(event.target.value)} />
      <input aria-label="Media size in bytes" type="number" min="0" value={sizeInput} onChange={event => setSizeInput(event.target.value)} />
      <button disabled={!handleInput.trim() || busy}>Add handle</button>
    </form>
    {items.length === 0 ? <p className="empty">No media handles yet. Upload a file or paste a handle.</p> : <div className="gallery">
      {items.map(item => <article className="media-item" key={item.handle}>
        <div className="preview">{item.previewUrl ? <img src={item.previewUrl} alt={`Preview of ${item.name}`} /> : item.contentType.startsWith("image/") ? <span>Image preview not loaded</span> : <span>▧ {item.contentType}</span>}</div>
        <div className="media-meta"><strong>{item.name}</strong><code>{item.handle}</code><span>{item.contentType} · {item.size.toLocaleString()} bytes</span></div>
        <div className="actions">
          {item.contentType.startsWith("image/") && <button disabled={item.busy || busy || items.some(candidate => candidate.busy)} onClick={() => void run(item, "preview")}>{item.previewUrl ? "Reload preview" : "Preview"}</button>}
          <button disabled={item.busy || busy || items.some(candidate => candidate.busy)} onClick={() => void run(item, "download")}>{item.busy ? "Working…" : "Download"}</button>
          {item.busy && <><progress aria-label={`Download progress for ${item.name}`} max={item.progress?.total || 1} value={item.progress?.done || 0} /><span>{(item.progress?.done || 0).toLocaleString()} / {(item.progress?.total || 0).toLocaleString()} bytes</span><button onClick={() => cancel.current?.abort()}>Cancel</button></>}
        </div>
        {item.error && <p role="alert" className="error">{item.error}</p>}
      </article>)}
    </div>}
    {error && <p role="alert" className="error">{error}</p>}
  </section>;
}
export function RoomView({ snapshot, initialConversationId = null, drafts = {}, onPersist }: { snapshot: AppSnapshotDto; initialConversationId?: string | null; drafts?: Record<string, string>; onPersist?: (changes: Partial<UiPreferences>) => void }) {
  const rooms = snapshot.rooms;
  const conversations = selectConversations(snapshot);
  const [selected, setSelected] = useState<RoomDto | null>(null);
  const [messages, setMessages] = useState<MessageDto[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [draft, setDraft] = useState("");
  const [sending, setSending] = useState(false);
  const [roomTicket, setRoomTicket] = useState("");
  const [joinTicket, setJoinTicket] = useState("");
  const [directory, setDirectory] = useState<Array<{ roomId: string; name: string; description: string; memberCount?: number; tags: string[] }>>([]);
  const [directoryQuery, setDirectoryQuery] = useState("");
  const [directoryLoading, setDirectoryLoading] = useState(false);
  const [roomActionBusy, setRoomActionBusy] = useState(false);
  const resumed = useRef(false);
  const draftWrite = useRef<number | undefined>(undefined);
  const latestDraft = useRef<{ id: string; text: string } | null>(null);
  function persistDrafts(next: Record<string, string>) { onPersist?.({ drafts: next }); }
  function rememberDraft(id: string, text: string) {
    latestDraft.current = { id, text };
    window.clearTimeout(draftWrite.current);
    draftWrite.current = window.setTimeout(() => {
      const entry = latestDraft.current; if (!entry) return;
      const next = { ...drafts };
      if (entry.text) next[entry.id] = entry.text; else delete next[entry.id];
      persistDrafts(next);
    }, 250);
  }
  useEffect(() => () => {
    window.clearTimeout(draftWrite.current);
    const entry = latestDraft.current;
    if (entry) { const next = { ...drafts }; if (entry.text) next[entry.id] = entry.text; else delete next[entry.id]; persistDrafts(next); }
  }, []);
  async function loadRoom(room: RoomDto) {
    const opened = await invoke<{ messages: MessageDto[] }>("open_room", { conversationId: room.id });
    setMessages(opened.messages.slice().reverse());
  }
  async function openRoom(room: RoomDto, markRead = true) {
    setSelected(room); setLoading(true); setError(""); setDraft(drafts[room.id] ?? ""); latestDraft.current = null;
    onPersist?.({ activeConversationId: room.id });
    try {
      await loadRoom(room);
      if (markRead) {
        const conversationId = Array.from(room.id.matchAll(/../g), match => Number.parseInt(match[0], 16));
        await invoke("mark_read", { request: { conversationId } });
      }
      appSubscriptions.resync();
    } catch (cause) { setError(String(cause)); setMessages([]); }
    finally { setLoading(false); }
  }
  useEffect(() => {
    if (resumed.current || !initialConversationId) return;
    const room = rooms.find(candidate => candidate.id === initialConversationId);
    if (room) { resumed.current = true; void openRoom(room, false); }
  }, [rooms, initialConversationId]);
  useEffect(() => {
    if (!selected) return;
    let current = true;
    void loadRoom(selected).catch(cause => { if (current) setError(String(cause)); });
    return () => { current = false; };
  }, [snapshot]);
  async function send(event: React.FormEvent) {
    event.preventDefault();
    const text = draft.trim(); if (!text || !selected || sending) return;
    setSending(true); setError("");
    try {
      const conversationId = Array.from(selected.id.matchAll(/../g), match => Number.parseInt(match[0], 16));
      await invoke("send_message", { args: { request: { idempotencyKey: crypto.randomUUID(), conversationId, text, threadTarget: null } } });
      setDraft(""); latestDraft.current = null;
      const next = { ...drafts }; delete next[selected.id]; persistDrafts(next);
      appSubscriptions.resync();
    } catch (cause) { setError(String(cause)); }
    finally { setSending(false); }
  }
  async function refreshDirectory() {
    setDirectoryLoading(true);
    try { setDirectory(await invoke<Array<{ roomId: string; name: string; description: string; memberCount?: number; tags: string[] }>>("list_directory")); setError(""); }
    catch (cause) { setError(`Room directory unavailable; showing the last received results. ${String(cause)}`); }
    finally { setDirectoryLoading(false); }
  }
  const visibleDirectory = directory.filter(room => {
    const query = directoryQuery.trim().toLocaleLowerCase();
    return !query || [room.name, room.description, ...room.tags].some(value => value.toLocaleLowerCase().includes(query));
  });
  async function createRoom() {
    setRoomActionBusy(true); setError("");
    try { const created = await invoke<{ topic: number[]; ticket: string }>("create_room"); setRoomTicket(created.ticket); appSubscriptions.resync(); }
    catch (cause) { setError(String(cause)); }
    finally { setRoomActionBusy(false); }
  }
  async function joinByTicket(ticket = joinTicket) {
    if (!ticket.trim() || roomActionBusy) return;
    setRoomActionBusy(true); setError("");
    try { await invoke("accept_invitation", { ticket }); setJoinTicket(""); appSubscriptions.resync(); }
    catch (cause) { setError(String(cause)); }
    finally { setRoomActionBusy(false); }
  }
  async function leaveSelectedRoom() {
    if (!selected || roomActionBusy) return;
    setRoomActionBusy(true); setError("");
    try { await invoke("leave_room", { topic: Array.from(selected.id.matchAll(/../g), match => Number.parseInt(match[0], 16)) }); setSelected(null); appSubscriptions.resync(); }
    catch (cause) { setError(String(cause)); }
    finally { setRoomActionBusy(false); }
  }
  const unread = (id: string) => snapshot.unread.find(item => item.conversation_id === id)?.count ?? 0;
  function openConversation(row: ConversationRow) {
    if (row.kind !== "room") return;
    const room = rooms.find(candidate => candidate.id === row.id);
    if (room) void openRoom(room);
  }
  return <section className="chat-shell" aria-label="Conversations" aria-roledescription="chat">
    <nav className="room-list" aria-label="Conversation navigation"><h2>Conversations</h2><div className="room-actions"><button disabled={roomActionBusy} onClick={() => void createRoom()}>Create room</button><form onSubmit={event => { event.preventDefault(); void joinByTicket(); }}><input aria-label="Invitation ticket" placeholder="Paste room ticket" value={joinTicket} onChange={event => setJoinTicket(event.target.value)} /><button disabled={roomActionBusy || !joinTicket.trim()}>Join</button></form><button disabled={directoryLoading} onClick={() => void refreshDirectory()}>{directoryLoading ? "Refreshing…" : "Refresh public rooms"}</button></div>{roomTicket && <p>Invitation: <code>{roomTicket}</code></p>}{directory.length > 0 && <section aria-label="Public room directory"><h3>Public rooms</h3><input aria-label="Search public rooms" placeholder="Search name, description, or tag" value={directoryQuery} onChange={event => setDirectoryQuery(event.target.value)} />{visibleDirectory.length === 0 ? <p className="empty">No public rooms match this search.</p> : visibleDirectory.map(room => <article key={room.roomId}><strong>{room.name}</strong><p>{room.description}</p>{room.tags.length > 0 && <small>{room.tags.join(" · ")}</small>}{room.memberCount != null && <small> · {room.memberCount} members</small>}</article>)}</section>}{conversations.length === 0 ? <p className="empty">No conversations yet.</p> : conversations.map(row => <button key={`${row.kind}:${row.id}`} data-conversation-id={row.id} className={selected?.id === row.id ? "room active" : "room"} aria-current={selected?.id === row.id ? "page" : undefined} onClick={() => openConversation(row)}><span className="conversation-label"><strong>{row.title}</strong><small>{row.kind === "direct" ? "Direct message" : "Room"}{row.subtitle ? ` · ${row.subtitle}` : ""}</small></span>{row.unreadCount > 0 && <b aria-label={`${row.unreadCount} unread`}>{row.unreadCount}</b>}</button>)}</nav>
    <section className="room-chat" aria-label="Room conversation">{selected ? <><header><h2>{selected.name || selected.id}</h2><small>{selected.participant_count ?? ""} participants</small><button disabled={roomActionBusy} onClick={() => void leaveSelectedRoom()}>Leave room</button></header><div className="messages" aria-live="polite">{loading ? <p>Loading messages…</p> : messages.length === 0 ? <p className="empty">No messages yet. Start the conversation.</p> : messages.map(message => <article className="message" key={message.id}><p>{message.body}</p><small>{message.sender_id === snapshot.identity?.id ? "You" : message.sender_id.slice(0, 12)} · {new Date(message.timestamp_ms).toLocaleTimeString()} {message.delivery_status && <span className="delivery">{message.delivery_status}</span>}</small></article>)}</div><form className="composer" onSubmit={send}><input aria-label="Message" placeholder="Write a message…" value={draft} onChange={event => { setDraft(event.target.value); if (selected) rememberDraft(selected.id, event.target.value); }} onKeyDown={event => { if (event.key === "Enter" && !event.shiftKey) { event.preventDefault(); event.currentTarget.form?.requestSubmit(); } }} /><button disabled={!draft.trim() || sending}>{sending ? "Sending…" : "Send"}</button></form></> : <div className="room-placeholder">Choose a room to view its history.</div>}{error && <p className="error" role="alert">{error}</p>}</section>
  </section>;
}

function BenchmarkPanel() {
  const canvas = useRef<HTMLCanvasElement>(null), gallery = useRef<HTMLDivElement>(null), video = useRef<HTMLDivElement>(null);
  const [running, setRunning] = useState(false); const [result, setResult] = useState("");
  async function run() { if (!canvas.current || !gallery.current || !video.current) return; setRunning(true); setResult(""); try { setResult(JSON.stringify(await runRealMediaBenchmark(canvas.current, gallery.current, video.current), null, 2)); } catch (error) { setResult(JSON.stringify({ error: String(error), stack: error instanceof Error ? error.stack : null }, null, 2)); } finally { setRunning(false); } }
  function exportJson() { const a = document.createElement("a"); a.href = URL.createObjectURL(new Blob([result], { type: "application/json" })); a.download = "media-rendering-linux-webkitgtk.json"; a.click(); setTimeout(() => URL.revokeObjectURL(a.href), 1000); }
  return <section aria-label="Benchmark"><h2>WebKitGTK media benchmark (test surface)</h2><button disabled={running} onClick={() => void run()}>{running ? "Benchmark running…" : "Run 5-trial benchmark"}</button>{result && <button onClick={exportJson}>Export raw JSON</button>}<p>One warm-up followed by five trials; media bytes use the real opaque-handle IPC.</p><canvas ref={canvas} width={640} height={360} /><div ref={gallery} className="gallery" /><div ref={video} /><pre id="benchmark-results">{result}</pre></section>;
}
function WorkspaceApp() {
  const [state, setState] = useState<SnapshotState>();
  const [section, setSection] = useState<"chats" | "media" | "settings">("chats");
  const [uiPreferences, setUiPreferences] = useState<UiPreferences | null>(null);
  const resumedSession = useRef(false);
  const endpointId = state?.snapshot?.identity?.id ?? null;
  useEffect(() => appSubscriptions.subscribe(setState), []);
  useEffect(() => { let live = true; void loadUiPreferences().then(value => { if (live) setUiPreferences(value); }); return () => { live = false; }; }, []);
  useEffect(() => {
    if (!uiPreferences || resumedSession.current) return;
    resumedSession.current = true;
    const navigation = uiPreferences.activeNavigation;
    if (uiPreferences.reopenLastConversation && (navigation === "chats" || navigation === "media" || navigation === "settings")) setSection(navigation);
  }, [uiPreferences]);
  function persistPreferences(changes: Partial<UiPreferences>) {
    setUiPreferences(current => {
      const next = { ...(current ?? defaultUiPreferences), ...changes };
      void saveUiPreferences(next).catch(() => {});
      return next;
    });
  }
  function navigate(next: "chats" | "media" | "settings") { setSection(next); persistPreferences({ activeNavigation: next }); }
  useEffect(() => {
    const resume = () => appSubscriptions.resync();
    window.addEventListener("focus", resume);
    document.addEventListener("visibilitychange", resume);
    return () => { window.removeEventListener("focus", resume); document.removeEventListener("visibilitychange", resume); };
  }, []);
  return <main className="app-shell">
    <header className="titlebar"><div className="brand"><div className="mark" aria-hidden="true">B</div><span>Boru</span></div><span className="titlebar-caption"></span>{endpointId && <code aria-label="Endpoint ID">{endpointId}</code>}<span className="status" role="status">{state ? "Connected" : "Connecting…"}</span></header>
    <div className="workspace">
      <nav className="navigation" aria-label="Main navigation">
        <span className="nav-label">WORKSPACE</span>
        <button className={section === "chats" ? "nav-item active" : "nav-item"} aria-current={section === "chats" ? "page" : undefined} onClick={() => navigate("chats")}><span aria-hidden="true">◉</span> Chats</button>
        <button className={section === "media" ? "nav-item active" : "nav-item"} aria-current={section === "media" ? "page" : undefined} onClick={() => navigate("media")}><span aria-hidden="true">▧</span> Shared media</button>
        <button className={section === "settings" ? "nav-item active" : "nav-item"} aria-current={section === "settings" ? "page" : undefined} onClick={() => navigate("settings")}><span aria-hidden="true">⚙</span> Settings</button>
        <div className="nav-footer"><span className="presence-dot" aria-hidden="true" />{state ? "Connected to Boru" : "Connecting to Boru"}</div>
      </nav>
      <section className="main-content" aria-label={section === "chats" ? "Chats" : section === "media" ? "Shared media" : "Settings"}>
        <CallsPanel />
        {section === "chats" ? state ? <><HomeDashboard snapshot={state.snapshot} onOpenRoom={() => document.querySelector(".room-list")?.scrollIntoView({ behavior: "smooth" })} onOpenMedia={() => setSection("media")} /><RoomView snapshot={state.snapshot} initialConversationId={uiPreferences?.reopenLastConversation ? uiPreferences.activeConversationId : null} drafts={uiPreferences?.drafts ?? {}} onPersist={persistPreferences} /></> : <div className="loading-state" role="status">Connecting to your conversations…</div> : section === "media" ? <MediaPanel /> : <AppearanceSettings />}
        {import.meta.env.VITE_MEDIA_BENCHMARK === "1" && <BenchmarkPanel />}
        <DialogGallery />
      </section>
    </div>
  </main>;
}

export function IdentityGate() {
  type Startup = { state: "no_identity" | "existing" | "selected"; endpointId?: string; displayName?: string };
  type Profile = { endpointId: string; displayName: string; hasExistingIdentity: boolean };
  const [startup, setStartup] = useState<Startup>();
  const [profiles, setProfiles] = useState<Profile[]>([]);
  const [displayName, setDisplayName] = useState("");
  const [confirmCreate, setConfirmCreate] = useState(false);
  const [active, setActive] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [privacyOpen, setPrivacyOpen] = useState(false);
  async function probe() {
    setError("");
    try {
      const result = await invoke<Startup>("get_startup_state");
      setStartup(result);
      if (result.state === "existing") setProfiles(await invoke<Profile[]>("list_profiles"));
      else if (result.state === "selected") setActive(true);
    } catch {
      // Backend errors can contain key material or paths; surface a safe message only.
      setError("Boru couldn't check your saved profiles.");
    }
  }
  useEffect(() => { void probe(); }, []);
  async function select(endpointId: string) {
    setBusy(true); setError("");
    try { await invoke<string>("select_identity", { endpointId }); setActive(true); }
    catch { setError("Boru couldn't open that profile. Nothing was changed."); }
    finally { setBusy(false); }
  }
  async function create() {
    setBusy(true); setError("");
    try {
      await invoke<string>("create_identity", { displayName: displayName.trim() || null });
      setConfirmCreate(false); setActive(true);
    } catch { setError("Boru couldn't create a profile. Nothing was changed."); }
    finally { setBusy(false); }
  }
  if (active) return <WorkspaceApp />;
  if (!startup) return <main className="identity-screen"><h1>Boru</h1>{error ? <><p role="alert">{error}</p><button onClick={() => void probe()}>Try again</button></> : <p role="status">Checking profiles…</p>}</main>;
  return <main className="identity-screen"><section className="identity-card" aria-labelledby="identity-title">
    <div className="mark" aria-hidden="true">B</div><h1 id="identity-title">{startup.state === "existing" ? "Choose a profile" : "Welcome to Boru"}</h1>
    <p>{t("onboarding.privacy.headline")}</p>
    {startup.state === "existing" ? <><h2>Existing profiles</h2>{profiles.length ? <ul className="profile-list">{profiles.map(profile => <li key={profile.endpointId}><div><strong>{profile.displayName || "Boru profile"}</strong><code>{profile.endpointId}</code></div><button disabled={busy} onClick={() => void select(profile.endpointId)}>Open profile</button></li>)}</ul> : <p>No existing profiles found.</p>}</> : <>
      <label htmlFor="profile-name">Display name <span>(optional)</span></label><input id="profile-name" maxLength={80} value={displayName} onChange={event => setDisplayName(event.target.value)} placeholder="How others will see you" />
      <p className="privacy-copy">{t("onboarding.privacy.identity")}</p>
      <button disabled={busy} onClick={() => setConfirmCreate(true)}>Create profile</button>
      {startup.state === "no_identity" && profiles.length > 0 && <button className="secondary" onClick={() => setStartup({ state: "existing" })}>Back to existing profiles</button>}
    </>}
    <button className="privacy-link" onClick={() => setPrivacyOpen(value => !value)}>{privacyOpen ? "Hide privacy information" : "Privacy information"}</button>
    {privacyOpen && <PrivacyInformation onContinue={() => setPrivacyOpen(false)} />}
    {error && <p className="error" role="alert">{error}</p>}
  </section>
  {confirmCreate && <div className="identity-confirm-backdrop"><section role="dialog" aria-modal="true" aria-labelledby="confirm-title" className="identity-confirm"><h2 id="confirm-title">Create a new identity?</h2><p>This makes a new local identity and cannot be undone. Your profile name is {displayName.trim() ? `“${displayName.trim()}”` : "not set"}.</p><button disabled={busy} onClick={() => void create()}>Confirm and create</button><button className="secondary" disabled={busy} onClick={() => setConfirmCreate(false)}>Cancel</button></section></div>}
  </main>;
}
export function App() { return <BoruErrorBoundary><IdentityGate /><ErrorToast /><Toaster position="top-right" richColors /></BoruErrorBoundary>; }


if (document.getElementById("root")) {
  createRoot(document.getElementById("root")!).render(
    <React.StrictMode><App /></React.StrictMode>,
  );
}