import { ipcInvoke as invoke } from "./ipc-metrics";

export interface MediaHandle { handle: string; max_chunk_bytes: number }
export type MediaErrorCode = "invalid_handle" | "expired" | "unauthorized" | "wrong_type" | "invalid_content_type" | "too_large" | "invalid_chunk" | "cancelled" | "io" | "unknown";
export class MediaTransferError extends Error {
  constructor(readonly code: MediaErrorCode, message: string = code) { super(message); this.name = "MediaTransferError"; }
}
export interface MediaProgress { transferredBytes: number; totalBytes: number }
export type ProgressCallback = (progress: MediaProgress) => void;

function typedError(error: unknown): MediaTransferError {
  const raw = typeof error === "string" ? error : error instanceof Error ? error.message : "unknown";
  const code = raw.toLowerCase().match(/invalid_handle|expired|unauthorized|wrong_type|invalid_content_type|too_large|invalid_chunk|cancelled|io/)?.[0] as MediaErrorCode | undefined;
  return new MediaTransferError(code ?? "unknown", raw);
}
async function call<T>(command: string, args: Record<string, unknown>): Promise<T> {
  try { return await invoke<T>(command, args); } catch (error) { throw typedError(error); }
}
const ALLOWED_CONTENT_TYPES = new Set(["image/png", "image/jpeg", "image/gif", "image/webp", "video/mp4", "video/webm", "application/octet-stream"]);
function validContentType(value: string): boolean { return ALLOWED_CONTENT_TYPES.has(value.toLowerCase()); }
const MIN_CHUNK_BYTES = 1;

/** Write one chunk: mediaWriteChunk(handle, offset, bytes: Uint8Array): Promise<number>; raw IPC body, max 1 MiB. */
export async function mediaWriteChunk(handle: string, offset: number, bytes: Uint8Array): Promise<number> {
  if (bytes.byteLength > 1024 * 1024) throw new MediaTransferError("invalid_chunk");
  return invoke<number>("media_write_chunk", bytes, { headers: { handle, offset: String(offset) } }).catch(error => { throw typedError(error); });
}

/** Upload bounded slices; never hands a filesystem path or whole file to IPC. */
export async function uploadMedia(file: File, onProgress: ProgressCallback, signal?: AbortSignal): Promise<{ handle: string; size: number }> {
  if (!validContentType(file.type)) throw new MediaTransferError("invalid_content_type", "Unsupported or missing media content type");
  const session = await call<MediaHandle>("media_begin_upload", { contentType: file.type });
  const chunkSize = Math.min(session.max_chunk_bytes, 1024 * 1024);
  if (!Number.isSafeInteger(chunkSize) || chunkSize < MIN_CHUNK_BYTES) throw new MediaTransferError("invalid_chunk");
  let offset = 0;
  try {
    while (offset < file.size) {
      if (signal?.aborted) throw new DOMException("Transfer cancelled", "AbortError");
      const end = Math.min(offset + chunkSize, file.size);
      const bytes = new Uint8Array(await file.slice(offset, end).arrayBuffer());
      if (signal?.aborted) throw new DOMException("Transfer cancelled", "AbortError");
      offset = await mediaWriteChunk(session.handle, offset, bytes);
      onProgress({ transferredBytes: offset, totalBytes: file.size });
    }
    const size = await call<number>("media_finish_upload", { handle: session.handle });
    if (size !== file.size) throw new MediaTransferError("io", "Uploaded size mismatch");
    return { handle: session.handle, size };
  } catch (error) {
    try { await call<void>("media_cancel", { handle: session.handle }); } catch { /* expiry or completed cancellation is harmless */ }
    throw error;
  }
}

/** Read one chunk: raw response, max 1 MiB. */
export async function mediaReadChunk(handle: string, offset: number): Promise<Uint8Array> {
  const bytes = await invoke<ArrayBuffer | Uint8Array>("media_read_chunk", undefined, { headers: { handle, offset: String(offset), limit: String(1024 * 1024) } }).catch(error => { throw typedError(error); });
  return bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
}

/** Compose an authorized handle into a Blob using bounded raw-byte IPC reads. */
export async function readMediaBlob(handle: string, contentType: string, onProgress: ProgressCallback, signal?: AbortSignal): Promise<Blob> {
  const chunks: BlobPart[] = [];
  let offset = 0;
  while (true) {
    if (signal?.aborted) throw new DOMException("Transfer cancelled", "AbortError");
    const data = await mediaReadChunk(handle, offset);
    if (data.byteLength > 1024 * 1024) throw new MediaTransferError("invalid_chunk", "Invalid read response");
    chunks.push(data.slice().buffer as ArrayBuffer);
    offset += data.byteLength;
    onProgress({ transferredBytes: offset, totalBytes: data.byteLength < 1024 * 1024 ? offset : 0 });
    if (data.byteLength < 1024 * 1024) return new Blob(chunks, { type: contentType });
  }
}

// Keep this adapter as the sole signature boundary for the streaming-download client.
export function saveMediaDownload(handle: string, fileName: string, contentType: string, onProgress: ProgressCallback, signal?: AbortSignal): Promise<void> {
  return downloadMedia(handle, fileName, contentType, onProgress, signal);
}

/** Stream raw IPC chunks directly into a user-selected file; memory stays <= one chunk. */
export async function downloadMedia(handle: string, fileName: string, contentType: string, onProgress: ProgressCallback, signal?: AbortSignal): Promise<void> {
  if (!validContentType(contentType)) throw new MediaTransferError("invalid_content_type");
  const picker = (window as Window & { showSaveFilePicker?: (options: { suggestedName: string }) => Promise<{ createWritable: () => Promise<WritableStream<Uint8Array>> }> }).showSaveFilePicker;
  if (!picker) throw new MediaTransferError("io", "Streaming save is unavailable in this webview");
  let writable: WritableStreamDefaultWriter<Uint8Array> | undefined;
  let offset = 0;
  try {
    const file = await picker({ suggestedName: fileName });
    writable = (await file.createWritable()).getWriter();
    while (true) {
      if (signal?.aborted) throw new DOMException("Transfer cancelled", "AbortError");
      const data = await mediaReadChunk(handle, offset);
      if (data.byteLength > 1024 * 1024) throw new MediaTransferError("invalid_chunk", "Invalid read response");
      if (data.byteLength) await writable.write(data);
      offset += data.byteLength;
      onProgress({ transferredBytes: offset, totalBytes: data.byteLength < 1024 * 1024 ? offset : 0 });
      if (data.byteLength < 1024 * 1024) break;
    }
    if (signal?.aborted) throw new DOMException("Transfer cancelled", "AbortError");
    await writable.close();
  } catch (error) {
    await writable?.abort(error).catch(() => undefined);
    try { await call<void>("media_cancel", { handle }); } catch { /* invalid/expired handle */ }
    throw error;
  }
}
