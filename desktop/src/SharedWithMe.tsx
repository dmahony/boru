import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { downloadQueue, type CatalogueFile, type FileDownload } from "./download-queue";

type Friend = { peerId: string; label: string };
export function SharedWithMe() {
  const [friends, setFriends] = useState<Friend[]>([]);
  const [peer, setPeer] = useState("");
  const [files, setFiles] = useState<CatalogueFile[]>([]);
  const [downloads, setDownloads] = useState<readonly FileDownload[]>([]);
  const [loading, setLoading] = useState(true);
  const [browsing, setBrowsing] = useState(false);
  const [hasBrowsed, setHasBrowsed] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => { let live = true; void invoke<Friend[]>("list_catalogue_friends").then(value => { if (live) { setFriends(value); setPeer(value[0]?.peerId ?? ""); } }).catch(cause => { if (live) setError(String(cause)); }).finally(() => { if (live) setLoading(false); }); return () => { live = false; }; }, []);
  useEffect(() => downloadQueue.subscribe(setDownloads), []);
  async function browse() { if (!peer) return; setBrowsing(true); setError(""); setFiles([]); setHasBrowsed(false); try { setFiles(await invoke<CatalogueFile[]>("fetch_friend_catalogue", { peerId: peer })); setHasBrowsed(true); } catch (cause) { setError(String(cause)); } finally { setBrowsing(false); } }
  async function start(file: CatalogueFile) { try { await downloadQueue.start(file, peer); } catch (cause) { setError(String(cause)); } }
  async function act(download: FileDownload, action: "cancel" | "retry") { try { await downloadQueue[action](download.id); } catch (cause) { setError(String(cause)); } }
  const selected = friends.find(friend => friend.peerId === peer);
  const rows = downloads.filter(item => item.remotePeer === peer);
  return <section aria-label="Shared with Me"><h2>Shared with Me</h2>
    {loading ? <p role="status">Loading friends…</p> : friends.length === 0 ? <p>No accepted friends to browse.</p> : <>
      <label>Friend <select aria-label="Friend" value={peer} onChange={event => { setPeer(event.target.value); setFiles([]); setHasBrowsed(false); }}>
        {friends.map(friend => <option key={friend.peerId} value={friend.peerId}>{friend.label}</option>)}
      </select></label>
      <button disabled={!peer || browsing} onClick={() => void browse()}>{browsing ? "Loading files…" : "Browse / refresh"}</button>
      {browsing && <p role="status">Loading shared files…</p>}
      {!browsing && files.length === 0 && !error && <p>{hasBrowsed ? "No shared files." : selected ? "No files loaded. Browse this friend’s shared files." : "No shared files."}</p>}
      <ul>{files.map(file => <li key={file.shared_file_id}><strong>{file.display_name}</strong>{" · "}{file.size_bytes} bytes {file.mime_type === "inode/directory" || file.children.length > 0 ? <span>Folders cannot be downloaded as a single file.</span> : <button onClick={() => void start(file)}>Download</button>}</li>)}</ul>
    </>}
    {error && <p role="alert">Catalogue/download error: {error}</p>}
    <h3>Downloads</h3>{rows.length === 0 ? <p>No downloads for this friend.</p> : <ul>{rows.map(item => <li key={item.id}>{item.contentHash} — {item.state} <progress aria-label={`Download progress ${item.id}`} max={item.totalBytes || 1} value={item.bytesDownloaded} /> {item.bytesDownloaded}/{item.totalBytes} {item.lastError && <span role="alert">{item.lastError}</span>} {item.state === "active" || item.state === "queued" ? <button onClick={() => void act(item, "cancel")}>Cancel</button> : item.state === "failed" || item.state === "cancelled" || item.state === "paused" ? <button onClick={() => void act(item, "retry")}>Retry</button> : null}</li>)}</ul>}
  </section>;
}
