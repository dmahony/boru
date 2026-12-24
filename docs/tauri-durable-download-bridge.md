# Tauri durable-download bridge contract

The Tauri bridge's `pause_download`, `cancel_download`, and `retry_download` commands accept the persisted SQLite download row ID (`i64`) and return only after `DesktopRuntime` applies the state transition. `retry_download` is valid only for paused/failed rows; it returns the row to `resolving_peer`, after which the worker obtains fresh authorization and verifies the content. Invalid/missing IDs and disallowed state transitions are errors.

`get_download(id)` and `list_downloads()` return persisted `DownloadDto` snapshots, including byte counters, state, retry metadata and terminal `lastError`; query these after actions and on startup rather than treating frontend state as authoritative. Progress can be refreshed by polling these projections; lifecycle event delivery is not added by this bridge.

Queue admission stays with the catalogue workflow: after destination and staging paths are selected/reserved, call `DesktopRuntime::queue_file_download(file, peer, download_dir, temp_path, destination_path)`. It returns the durable row ID. Do not accept arbitrary paths from untrusted webview payloads; the caller must apply existing path reservation/sanitization. Expose any future queue command only where it can preserve that validation boundary. The Tauri status/action surface intentionally does not invent a second queue schema or duplicate catalogue validation.

Terminal outcomes are persisted row states (complete/completed, failed, cancelled); consumers should use the returned `state` and optional `lastError`, not infer success from a command response alone. `DesktopRuntime::file_download(s)` reads SQLite, so rows survive application restart.
