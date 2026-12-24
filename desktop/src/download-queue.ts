import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/** Authoritative download row persisted by the Rust desktop runtime. */
export interface FileDownload {
  id: number;
  contentHash: string;
  remotePeer: string;
  state:
    | "queued"
    | "resolving_peer"
    | "requesting_permission"
    | "downloading"
    | "verifying"
    | "complete"
    | "completed"
    | "paused"
    | "failed"
    | "cancelled"
    | "version_mismatch";
  bytesDownloaded: number;
  totalBytes: number;
  lastError: string | null;
  retryCount: number;
}

export type DownloadQueueListener = (
  downloads: readonly FileDownload[],
) => void;

export interface CatalogueFile {
  shared_file_id: string;
  display_name: string;
  description: string | null;
  mime_type: string;
  size_bytes: number;
  content_hash: string;
  version_number: number;
  updated_at_ms: number;
  collection_ids: string[];
  children: CatalogueFile[];
}

/** Tauri IPC adapter for durable downloads. No networking is implemented here. */
export const downloadQueue = {
  list(): Promise<FileDownload[]> {
    return invoke<FileDownload[]>("list_file_downloads");
  },
  start(file: CatalogueFile, peerId: string): Promise<FileDownload> {
    return invoke<FileDownload>("queue_file_download", { file, peerId });
  },
  cancel(downloadId: number): Promise<FileDownload> {
    return invoke<FileDownload>("cancel_file_download", { downloadId });
  },
  retry(downloadId: number): Promise<FileDownload> {
    return invoke<FileDownload>("retry_file_download", { downloadId });
  },
  pause(downloadId: number): Promise<FileDownload> {
    return invoke<FileDownload>("pause_file_download", { downloadId });
  },

  /**
   * Subscribe to authoritative persisted state. Register the event listener before
   * fetching the initial snapshot so changes during startup are not lost. The
   * returned disposer cleans up even if unmount happens while listen() is pending.
   */
  subscribe(
    listener: DownloadQueueListener,
    onError: (cause: unknown) => void,
  ): () => void {
    let active = true;
    let unlisten: UnlistenFn | undefined;
    let pendingEvent = false;
    const publish = (items: FileDownload[]) => {
      if (!active) return;
      listener(items);
    };
    void (async () => {
      try {
        const stop = await listen<FileDownload>("boru://file-download", () => {
          pendingEvent = true;
          void downloadQueue
            .list()
            .then(publish)
            .catch((cause) => {
              if (active) onError(cause);
            });
        });
        if (!active) {
          stop();
          return;
        }
        unlisten = stop;
        const initial = await downloadQueue.list();
        publish(initial);
        if (pendingEvent && active) {
          pendingEvent = false;
          publish(await downloadQueue.list());
        }
      } catch (cause) {
        // Never leave an event subscription alive after its initial snapshot fails.
        unlisten?.();
        unlisten = undefined;
        if (active) onError(cause);
      }
    })();
    return () => {
      active = false;
      unlisten?.();
      unlisten = undefined;
    };
  },
};
