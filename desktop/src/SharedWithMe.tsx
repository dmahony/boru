import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  downloadQueue,
  type CatalogueFile,
  type FileDownload,
} from "./download-queue";

type Friend = { peerId: string; label: string };
function canCancelDownload(state: FileDownload["state"]): boolean {
  return (
    state === "queued" ||
    state === "resolving_peer" ||
    state === "requesting_permission" ||
    state === "downloading" ||
    state === "verifying"
  );
}
function canRetryDownload(state: FileDownload["state"]): boolean {
  return state === "failed" || state === "paused";
}

export function SharedWithMe() {
  const [friends, setFriends] = useState<Friend[]>([]);
  const [peer, setPeer] = useState("");
  const [files, setFiles] = useState<CatalogueFile[]>([]);
  const [downloads, setDownloads] = useState<readonly FileDownload[]>([]);
  const [loading, setLoading] = useState(true);
  const [browsing, setBrowsing] = useState(false);
  const [hasBrowsed, setHasBrowsed] = useState(false);
  const [error, setError] = useState("");
  const [queueError, setQueueError] = useState("");
  const [queueLoading, setQueueLoading] = useState(true);
  const [queueReload, setQueueReload] = useState(0);
  useEffect(() => {
    let live = true;
    void invoke<Friend[]>("list_catalogue_friends")
      .then((value) => {
        if (live) {
          setFriends(value);
          setPeer(value[0]?.peerId ?? "");
        }
      })
      .catch((cause) => {
        if (live) setError(String(cause));
      })
      .finally(() => {
        if (live) setLoading(false);
      });
    return () => {
      live = false;
    };
  }, []);
  useEffect(
    () =>
      downloadQueue.subscribe(
        (items) => {
          setDownloads(items);
          setQueueError("");
          setQueueLoading(false);
        },
        () => {
          setQueueError("Downloads could not be loaded or refreshed.");
          setQueueLoading(false);
        },
      ),
    [queueReload],
  );
  async function browse() {
    if (!peer) return;
    setBrowsing(true);
    setError("");
    setFiles([]);
    setHasBrowsed(false);
    try {
      setFiles(
        await invoke<CatalogueFile[]>("fetch_friend_catalogue", {
          peerId: peer,
        }),
      );
      setHasBrowsed(true);
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBrowsing(false);
    }
  }
  function updateDownload(updated: FileDownload) {
    setDownloads((current) =>
      current.some((item) => item.id === updated.id)
        ? current.map((item) => (item.id === updated.id ? updated : item))
        : [updated, ...current],
    );
  }
  async function start(file: CatalogueFile) {
    try {
      updateDownload(await downloadQueue.start(file, peer));
      setError("");
    } catch (cause) {
      setError(String(cause));
    }
  }
  async function act(download: FileDownload, action: "cancel" | "retry") {
    try {
      updateDownload(await downloadQueue[action](download.id));
      setError("");
    } catch (cause) {
      setError(String(cause));
    }
  }
  const selected = friends.find((friend) => friend.peerId === peer);
  const rows = downloads.filter((item) => item.remotePeer === peer);
  return (
    <section aria-label="Shared with Me">
      <h2>Shared with Me</h2>
      {loading ? (
        <p role="status">Loading friends…</p>
      ) : friends.length === 0 ? (
        <p>No accepted friends to browse.</p>
      ) : (
        <>
          <label>
            Friend{" "}
            <select
              aria-label="Friend"
              value={peer}
              onChange={(event) => {
                setPeer(event.target.value);
                setFiles([]);
                setHasBrowsed(false);
              }}
            >
              {friends.map((friend) => (
                <option key={friend.peerId} value={friend.peerId}>
                  {friend.label}
                </option>
              ))}
            </select>
          </label>
          <button disabled={!peer || browsing} onClick={() => void browse()}>
            {browsing ? "Loading files…" : "Browse / refresh"}
          </button>
          {browsing && <p role="status">Loading shared files…</p>}
          {!browsing && files.length === 0 && !error && (
            <p>
              {hasBrowsed
                ? "No shared files."
                : selected
                  ? "No files loaded. Browse this friend’s shared files."
                  : "No shared files."}
            </p>
          )}
          <ul>
            {files.map((file) => (
              <li key={file.shared_file_id}>
                <strong>{file.display_name}</strong>
                {" · "}
                {file.size_bytes} bytes{" "}
                {file.mime_type === "inode/directory" ||
                file.children.length > 0 ? (
                  <span>Folders cannot be downloaded as a single file.</span>
                ) : (
                  <button onClick={() => void start(file)}>Download</button>
                )}
              </li>
            ))}
          </ul>
        </>
      )}
      {error && <p role="alert">Catalogue/download error: {error}</p>}
      <h3>Downloads</h3>
      {queueError && (
        <p role="alert">
          {queueError}{" "}
          <button
            onClick={() => {
              setQueueError("");
              setQueueLoading(true);
              setQueueReload((value) => value + 1);
            }}
          >
            Retry download list
          </button>
        </p>
      )}
      {queueLoading ? (
        <p role="status">Loading downloads…</p>
      ) : rows.length === 0 ? (
        <p>No downloads for this friend.</p>
      ) : (
        <ul>
          {rows.map((item) => (
            <li key={item.id}>
              {item.contentHash} — {item.state}{" "}
              <progress
                aria-label={`Download progress ${item.id}`}
                max={item.totalBytes || 1}
                value={item.bytesDownloaded}
              />{" "}
              {item.bytesDownloaded}/{item.totalBytes}{" "}
              {item.lastError && <span role="alert">{item.lastError}</span>}{" "}
              {canCancelDownload(item.state) ? (
                <button onClick={() => void act(item, "cancel")}>Cancel</button>
              ) : canRetryDownload(item.state) ? (
                <button onClick={() => void act(item, "retry")}>Retry</button>
              ) : null}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
