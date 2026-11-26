import React, { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { rt } from "./i18n";
import { parseRoute, routeUrl, type Route } from "./navigation";
import type { AppSnapshotDto, MessageDto, RoomDto } from "./contract";
import { createRoot } from "react-dom/client";
import { appSubscriptions, type SnapshotState } from "./subscriptions";
import { DialogGallery } from "./dialogs";
import { Toaster } from "./components/ui";
import { BoruErrorBoundary, ErrorToast } from "./errors";
import { MediaTransferError, readMediaBlob, saveMediaDownload, uploadMedia } from "./media-client";
import { runRealMediaBenchmark } from "./media-benchmark";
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
  return <section className="appearance-settings" aria-label={rt("settings.appearance")}><h2>{rt("settings.appearance")}</h2>
    {!ready ? <p>{rt("settings.loading")}</p> : <div className="settings-controls">
      <label>{rt("settings.theme")} <select value={preferences.theme} onChange={event => void update({ ...preferences, theme: event.target.value as DesktopPreferences["theme"] })}><option value="light">{rt("settings.light")}</option><option value="dark">{rt("settings.dark")}</option><option value="amoled">{rt("settings.amoled")}</option></select></label>
      <label>{rt("settings.fontSize")} <input type="range" min="12" max="24" value={preferences.font_size} onChange={event => void update({ ...preferences, font_size: Number(event.target.value) })} /> {preferences.font_size}px</label>
      <label>{rt("settings.scale")} <input type="range" min="80" max="140" step="5" value={preferences.scale} onChange={event => void update({ ...preferences, scale: Number(event.target.value) })} /> {preferences.scale}%</label>
      <label>{rt("settings.accent")} <input type="color" value={preferences.accent || "#79d6bd"} onChange={event => void update({ ...preferences, accent: event.target.value })} /></label>
      <h3>{rt("settings.notificationsPrivacy")}</h3>
      <label>{rt("settings.notificationPolicy")} <select value={preferences.notification_policy} onChange={event => void update({ ...preferences, notification_policy: event.target.value as DesktopPreferences["notification_policy"] })}><option value="all">{rt("settings.allMessages")}</option><option value="mentions_only">{rt("settings.mentionsOnly")}</option><option value="muted">{rt("settings.muted")}</option></select></label>
      <label><input type="checkbox" checked={preferences.sound_enabled} onChange={event => void update({ ...preferences, sound_enabled: event.target.checked })} /> {rt("settings.notificationSounds")}</label>
      <label><input type="checkbox" checked={preferences.show_presence_indicator} onChange={event => void update({ ...preferences, show_presence_indicator: event.target.checked })} /> {rt("settings.showPresence")}</label>
      <label><input type="checkbox" checked={preferences.typing_indicators_enabled} onChange={event => void update({ ...preferences, typing_indicators_enabled: event.target.checked })} /> {rt("settings.typing")}</label>
      <label><input type="checkbox" checked={preferences.share_direct_addresses} onChange={event => void update({ ...preferences, share_direct_addresses: event.target.checked })} /> {rt("settings.shareAddresses")}</label>
      <h3>{rt("settings.network")}</h3>
      <label><input type="checkbox" checked={preferences.keep_running} onChange={event => void update({ ...preferences, keep_running: event.target.checked })} /> {rt("settings.keepRunning")} <small>({rt("settings.restartRequired")})</small></label>
      <p role="note">{rt("settings.restartOptions", { options: preferences.restart_required.join(", ") })}</p>
    </div>}{error && <p className="error" role="alert">{rt("settings.saveFailed", { error })}</p>}<p>{rt("settings.immediate")}</p>
  </section>;
}

type MediaItem = { handle: string; contentType: string; size: number; name: string; progress?: { done: number; total: number }; error?: string; busy?: boolean; previewUrl?: string };
function errorText(cause: unknown): string {
  return cause instanceof MediaTransferError ? rt("media.failed", { code: cause.code, message: cause.message }) : cause instanceof DOMException && cause.name === "AbortError" ? rt("media.cancelled") : String(cause);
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
  return <section className="media-panel" aria-label={rt("media.title")} aria-labelledby="media-transfer-heading">
    <h2 id="media-transfer-heading">{rt("media.title")}</h2>
    <p>{rt("media.description")}</p>
    <input ref={input} hidden type="file" accept="image/*,video/*,audio/*" onChange={event => { void selectFile(event.currentTarget.files?.[0]); event.currentTarget.value = ""; }} />
    <button disabled={busy} onClick={() => input.current?.click()}>{rt("media.choose")}</button>
    <form className="handle-form" onSubmit={addHandle}>
      <input aria-label={rt("media.handle")} placeholder={rt("media.paste")} value={handleInput} onChange={event => setHandleInput(event.target.value)} />
      <input aria-label={rt("media.type")} value={typeInput} onChange={event => setTypeInput(event.target.value)} />
      <input aria-label={rt("media.size")} type="number" min="0" value={sizeInput} onChange={event => setSizeInput(event.target.value)} />
      <button disabled={!handleInput.trim() || busy}>{rt("media.add")}</button>
    </form>
    {items.length === 0 ? <p className="empty">{rt("media.empty")}</p> : <div className="gallery">
      {items.map(item => <article className="media-item" key={item.handle}>
        <div className="preview">{item.previewUrl ? <img src={item.previewUrl} alt={rt("media.previewOf", { name: item.name })} /> : item.contentType.startsWith("image/") ? <span>{rt("media.previewMissing")}</span> : <span>▧ {item.contentType}</span>}</div>
        <div className="media-meta"><strong>{item.name}</strong><code>{item.handle}</code><span>{item.contentType} · {rt("media.byteCount", { count: item.size.toLocaleString() })}</span></div>
        <div className="actions">
          {item.contentType.startsWith("image/") && <button disabled={item.busy || busy || items.some(candidate => candidate.busy)} onClick={() => void run(item, "preview")}>{item.previewUrl ? rt("media.reload") : rt("media.preview")}</button>}
          <button disabled={item.busy || busy || items.some(candidate => candidate.busy)} onClick={() => void run(item, "download")}>{item.busy ? rt("media.working") : rt("media.download")}</button>
          {item.busy && <><progress aria-label={rt("media.progress", { name: item.name })} max={item.progress?.total || 1} value={item.progress?.done || 0} /><span>{rt("media.progressCount", { done: (item.progress?.done || 0).toLocaleString(), total: (item.progress?.total || 0).toLocaleString() })}</span><button onClick={() => cancel.current?.abort()}>{rt("media.cancel")}</button></>}
        </div>
        {item.error && <p role="alert" className="error">{item.error}</p>}
      </article>)}
    </div>}
    {error && <p role="alert" className="error">{error}</p>}
  </section>;
}
export function RoomView({ snapshot, routeRoomId, onNavigate = () => {} }: { snapshot: AppSnapshotDto; routeRoomId?: string; onNavigate?: (route: Route) => void }) {
  const rooms = snapshot.rooms;
  const [selected, setSelected] = useState<RoomDto | null>(null);
  const [messages, setMessages] = useState<MessageDto[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [draft, setDraft] = useState("");
  const drafts = useRef(new Map<string, string>());
  const [sending, setSending] = useState(false);
  async function loadRoom(room: RoomDto) {
    const opened = await invoke<{ messages: MessageDto[] }>("open_room", { conversationId: room.id });
    setMessages(opened.messages.slice().reverse());
  }
  async function openRoom(room: RoomDto) {
    if (selected) drafts.current.set(selected.id, draft);
    setSelected(room); setDraft(drafts.current.get(room.id) ?? ""); setLoading(true); setError(""); onNavigate({ page: "conversations", conversationId: room.id });
    try {
      await loadRoom(room);
      const conversationId = Array.from(room.id.matchAll(/../g), match => Number.parseInt(match[0], 16));
      await invoke("mark_read", { request: { conversationId } });
      appSubscriptions.resync();
    } catch (cause) { setError(String(cause)); setMessages([]); }
    finally { setLoading(false); }
  }
  useEffect(() => {
    if (routeRoomId && routeRoomId !== selected?.id) { const room = rooms.find(item => item.id === routeRoomId); if (room) void openRoom(room); }
  }, [routeRoomId, rooms]);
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
      setDraft(""); drafts.current.set(selected.id, "");
      appSubscriptions.resync();
    } catch (cause) { setError(String(cause)); }
    finally { setSending(false); }
  }
  const unread = (id: string) => snapshot.unread.find(item => item.conversation_id === id)?.count ?? 0;
  return <section className="chat-shell" aria-label={rt("room.rooms")} aria-roledescription="chat">
    <nav className="room-list" aria-label={rt("room.rooms")}><h2>{rt("room.rooms")}</h2>{rooms.length === 0 ? <p className="empty">{rt("room.empty")}</p> : rooms.map(room => <button key={room.id} className={selected?.id === room.id ? "room active" : "room"} onClick={() => void openRoom(room)}><span>{room.name || room.id.slice(0, 12)}</span>{unread(room.id) > 0 && <b aria-label={rt("room.unread", { count: unread(room.id) })}>{unread(room.id)}</b>}</button>)}</nav>
    <section className="room-chat" aria-label={rt("room.conversation")}>{selected ? <><header><h2>{selected.name || selected.id}</h2><small>{rt("room.participants", { count: selected.participant_count ?? 0 })}</small></header><div className="messages" aria-live="polite">{loading ? <p>{rt("room.loading")}</p> : messages.length === 0 ? <p className="empty">{rt("room.messagesEmpty")}</p> : messages.map(message => <article className="message" key={message.id}><p>{message.body}</p><small>{message.sender_id === snapshot.identity?.id ? rt("room.you") : message.sender_id.slice(0, 12)} · {new Date(message.timestamp_ms).toLocaleTimeString()} {message.delivery_status && <span className="delivery">{message.delivery_status}</span>}</small></article>)}</div><form className="composer" onSubmit={send}><input className="composer-input" aria-label={rt("room.message")} placeholder={rt("room.write")} value={draft} onChange={event => { setDraft(event.target.value); if (selected) drafts.current.set(selected.id, event.target.value); }} onKeyDown={event => { if (event.key === "Enter" && !event.shiftKey) { event.preventDefault(); event.currentTarget.form?.requestSubmit(); } }} /><button disabled={!draft.trim() || sending}>{sending ? rt("room.sending") : rt("room.send")}</button></form></> : <div className="room-placeholder">{rt("room.choose")}</div>}{error && <p className="error" role="alert">{error}</p>}</section>
  </section>;
}

function BenchmarkPanel() {
  const canvas = useRef<HTMLCanvasElement>(null), gallery = useRef<HTMLDivElement>(null), video = useRef<HTMLDivElement>(null);
  const [running, setRunning] = useState(false); const [result, setResult] = useState("");
  async function run() { if (!canvas.current || !gallery.current || !video.current) return; setRunning(true); setResult(""); try { setResult(JSON.stringify(await runRealMediaBenchmark(canvas.current, gallery.current, video.current), null, 2)); } catch (error) { setResult(JSON.stringify({ error: String(error), stack: error instanceof Error ? error.stack : null }, null, 2)); } finally { setRunning(false); } }
  function exportJson() { const a = document.createElement("a"); a.href = URL.createObjectURL(new Blob([result], { type: "application/json" })); a.download = "media-rendering-linux-webkitgtk.json"; a.click(); setTimeout(() => URL.revokeObjectURL(a.href), 1000); }
  return <section aria-label={rt("benchmark.label")}><h2>{rt("benchmark.title")}</h2><button disabled={running} onClick={() => void run()}>{running ? rt("benchmark.running") : rt("benchmark.run")}</button>{result && <button onClick={exportJson}>{rt("benchmark.export")}</button>}<p>{rt("benchmark.description")}</p><canvas ref={canvas} width={640} height={360} /><div ref={gallery} className="gallery" /><div ref={video} /><pre id="benchmark-results">{result}</pre></section>;
}
function WorkspaceApp() {
  const [state, setState] = useState<SnapshotState>();
  const [route, setRoute] = useState<Route>(() => parseRoute(window.location.hash));
  const section = route.page === "shared-files" ? "media" : route.page === "settings" ? "settings" : route.page === "conversations" ? "chats" : route.page;
  const navigate = (next: Route) => { const url = routeUrl(next); if (window.location.hash !== url) window.location.hash = url.slice(1); setRoute(next); };
  useEffect(() => { const sync = () => setRoute(parseRoute(window.location.hash)); window.addEventListener("hashchange", sync); return () => window.removeEventListener("hashchange", sync); }, []);
  useEffect(() => { const key = (event: KeyboardEvent) => { if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") { event.preventDefault(); navigate({ page: "conversations" }); window.setTimeout(() => document.querySelector<HTMLInputElement>("input.composer-input")?.focus(), 0); return; } if (event.altKey && /^[1-7]$/.test(event.key)) { event.preventDefault(); navigate({ page: ["conversations", "directory", "friends", "shared-files", "tunnels", "settings", "call"][Number(event.key)-1] as Route["page"] }); } if (event.key === "Escape" && route.page === "conversations" && route.conversationId) navigate({ page: "conversations" }); }; window.addEventListener("keydown", key); return () => window.removeEventListener("keydown", key); }, [route]);
  const endpointId = state?.snapshot?.identity?.id ?? null;
  useEffect(() => appSubscriptions.subscribe(setState), []);
  useEffect(() => {
    const resume = () => appSubscriptions.resync();
    window.addEventListener("focus", resume);
    document.addEventListener("visibilitychange", resume);
    return () => { window.removeEventListener("focus", resume); document.removeEventListener("visibilitychange", resume); };
  }, []);
  return <main className="app-shell">
    <header className="titlebar"><div className="brand"><div className="mark" aria-hidden="true">B</div><span>Boru</span></div><span className="titlebar-caption">{rt("app.tagline")}</span>{endpointId && <code aria-label={rt("identity.endpointId")}>{endpointId}</code>}<span className="status" role="status">{rt(state ? "app.connected" : "app.connecting")}</span></header>
    <div className="workspace">
      <nav className="navigation" aria-label={rt("app.navigation")}>
        <span className="nav-label">{rt("app.workspace")}</span>
        {([{ page: "conversations", key: "app.chats", icon: "◉" }, { page: "directory", key: "route.directory", icon: "⌕" }, { page: "friends", key: "route.friends", icon: "♙" }, { page: "shared-files", key: "app.sharedMedia", icon: "▧" }, { page: "tunnels", key: "route.tunnels", icon: "⇄" }, { page: "settings", key: "app.settings", icon: "⚙" }, { page: "call", key: "route.call", icon: "◖" }] as const).map((item, index) => <button key={item.page} className={route.page === item.page ? "nav-item active" : "nav-item"} aria-current={route.page === item.page ? "page" : undefined} onClick={() => navigate({ page: item.page } as Route)}><span aria-hidden="true">{item.icon}</span> {rt(item.key)} <kbd>Alt+{index + 1}</kbd></button>)}
        <div className="nav-footer"><span className="presence-dot" aria-hidden="true" />{rt(state ? "app.connectedTo" : "app.connectingTo")}</div>
      </nav>
      <section className="main-content" aria-label={rt(section === "chats" ? "app.chats" : section === "media" ? "app.sharedMedia" : section === "settings" ? "app.settings" : `route.${section}`)}>
        {section === "chats" ? state ? <RoomView snapshot={state.snapshot} routeRoomId={route.page === "conversations" ? route.conversationId : undefined} onNavigate={navigate} /> : <div className="loading-state" role="status">{rt("app.connectingConversations")}</div> : section === "media" ? <MediaPanel /> : section === "settings" ? <AppearanceSettings /> : section === "friends" ? <section aria-label={rt("route.friends")}><h2>{rt("route.friends")}</h2>{state?.snapshot.direct_messages.length ? state.snapshot.direct_messages.map(friend => <button key={friend.id} onClick={() => navigate({ page: "conversations", conversationId: friend.id })}>{friend.peer_name}</button>) : <p>{rt("route.friendsEmpty")}</p>}</section> : <section><h2>{rt(`route.${section}`)}</h2><p>{rt(`route.${section}Description`)}</p></section>}
        {import.meta.env.VITE_MEDIA_BENCHMARK === "1" && <BenchmarkPanel />}
        <DialogGallery />
      </section>
    </div>
  </main>;
}

function IdentityGate() {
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
      setError(rt("identity.probeError"));
    }
  }
  useEffect(() => { void probe(); }, []);
  async function select(endpointId: string) {
    setBusy(true); setError("");
    try { await invoke<string>("select_identity", { endpointId }); setActive(true); }
    catch { setError(rt("identity.openError")); }
    finally { setBusy(false); }
  }
  async function create() {
    setBusy(true); setError("");
    try {
      await invoke<string>("create_identity", { displayName: displayName.trim() || null });
      setConfirmCreate(false); setActive(true);
    } catch { setError(rt("identity.createError")); }
    finally { setBusy(false); }
  }
  if (active) return <WorkspaceApp />;
  if (!startup) return <main className="identity-screen"><h1>Boru</h1>{error ? <><p role="alert">{error}</p><button onClick={() => void probe()}>{rt("identity.tryAgain")}</button></> : <p role="status">{rt("identity.checking")}</p>}</main>;
  return <main className="identity-screen"><section className="identity-card" aria-labelledby="identity-title">
    <div className="mark" aria-hidden="true">B</div><h1 id="identity-title">{startup.state === "existing" ? rt("identity.choose") : rt("identity.welcome")}</h1>
    <p>{rt("identity.tagline")}</p>
    {startup.state === "existing" ? <><h2>{rt("identity.existing")}</h2>{profiles.length ? <ul className="profile-list">{profiles.map(profile => <li key={profile.endpointId}><div><strong>{profile.displayName || rt("identity.defaultProfile")}</strong><code>{profile.endpointId}</code></div><button disabled={busy} onClick={() => void select(profile.endpointId)}>{rt("identity.open")}</button></li>)}</ul> : <p>{rt("identity.none")}</p>}</> : <>
      <label htmlFor="profile-name">{rt("identity.displayName")} <span>{rt("identity.optional")}</span></label><input id="profile-name" maxLength={80} value={displayName} onChange={event => setDisplayName(event.target.value)} placeholder={rt("identity.placeholder")} />
      <p className="privacy-copy">{rt("identity.privacyCopy")}</p>
      <button disabled={busy} onClick={() => setConfirmCreate(true)}>{rt("identity.create")}</button>
      {startup.state === "no_identity" && profiles.length > 0 && <button className="secondary" onClick={() => setStartup({ state: "existing" })}>{rt("identity.back")}</button>}
    </>}
    <button className="privacy-link" onClick={() => setPrivacyOpen(value => !value)}>{privacyOpen ? rt("identity.hidePrivacy") : rt("identity.privacy")}</button>
    {privacyOpen && <aside className="privacy-info"><h2>{rt("identity.privacyTitle")}</h2><p>{rt("identity.privacyDetails")}</p></aside>}
    {error && <p className="error" role="alert">{error}</p>}
  </section>
  {confirmCreate && <div className="identity-confirm-backdrop"><section role="dialog" aria-modal="true" aria-labelledby="confirm-title" className="identity-confirm"><h2 id="confirm-title">{rt("identity.confirmTitle")}</h2><p>{rt("identity.confirmCopy", { name: displayName.trim() ? `“${displayName.trim()}”` : "not set" })}</p><button disabled={busy} onClick={() => void create()}>{rt("identity.confirm")}</button><button className="secondary" disabled={busy} onClick={() => setConfirmCreate(false)}>{rt("identity.cancel")}</button></section></div>}
  </main>;
}
export function App() { return <BoruErrorBoundary><IdentityGate /><ErrorToast /><Toaster position="top-right" richColors /></BoruErrorBoundary>; }

createRoot(document.getElementById("root")!).render(
  <React.StrictMode><App /></React.StrictMode>,
);
