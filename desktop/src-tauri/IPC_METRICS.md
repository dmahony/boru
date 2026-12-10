# Tauri IPC metrics

These metrics are opt-in, aggregate-only diagnostics. They are disabled by default, and the backend and frontend switches are independent:

- **Rust event-emission metrics:** set `BORU_TAURI_IPC_METRICS=1` in the environment of the running desktop application. The Rust collector checks this at runtime. Unset the variable or use any other value to disable it.
- **Frontend IPC metrics:** set `VITE_BORU_IPC_METRICS=1` when building the frontend. This is a build-time Vite setting. Omitting it or using another value disables frontend collection. Enabling either switch does not enable the other.

## What is measured

The Rust collector in `desktop/src-tauri/src/ipc_metrics.rs` aggregates by static operation label into `count`, `elapsed_ns` (sum of elapsed nanoseconds), and `payload_bytes` (sum of supplied byte counts). Its `snapshot()` returns a clone of the in-memory aggregate map. Collection is process-local; there is no persistence or reset API, so totals accumulate for that process lifetime. This snapshot API is for tests/diagnostic follow-up, not a user-facing panel or CLI command.

The frontend collector in `desktop/src/ipc-metrics.ts` aggregates by `command:<name>` or `event:<name>` into `count`, `elapsedMs` (sum of elapsed milliseconds), `payloadBytes` (sum of sizes that could be determined), and `sized` (number of payload values successfully sized). `ipcMetricsSnapshot()` returns a frozen in-memory snapshot; it has no reset API, and totals accumulate for the lifetime of that frontend process. The source exposes the snapshot function for code/tests/diagnostic follow-up; it does not provide a CLI command or UI panel.

Frontend payload sizing uses `byteLength` for `ArrayBuffer` and typed-array/DataView inputs; other values are measured as UTF-8 bytes of their JSON serialization. An undefined serialization is counted as zero bytes; if serialization throws, that value is not included in `payloadBytes` or `sized`. Successful command calls measure input arguments and returned values; rejected calls measure input arguments only. Event listeners measure the event payload. The listener duration measures the synchronous handler invocation, not asynchronous work subsequently scheduled by that handler.

## Instrumented boundaries

Coverage is explicit, not automatic. Frontend command calls routed through the `ipcInvoke` wrapper are the callsites in `desktop/src/main.tsx`, `desktop/src/uiPreferences.ts`, `desktop/src/dialogs.tsx`, `desktop/src/room-client.ts`, and `desktop/src/media-client.ts`. The explicit event-listener wrapper is used for the subscriptions in `desktop/src/subscriptions.ts`, listening to `boru://ui-event` and `boru://resnapshot-required`. On the Rust side, metrics wrap emission of those two backend events in `desktop/src-tauri/src/lib.rs` (`boru://ui-event` carries the serialized event envelope size; `boru://resnapshot-required` has an empty payload).

This does not instrument every registered Tauri command, direct Tauri invocation, or event path: calls that bypass the listed frontend wrappers are outside the frontend metrics. Adding an IPC path does not automatically add coverage; instrument only an explicit, reviewed boundary.

## Privacy and interpretation

Only aggregate operation labels, counts, elapsed durations, and byte totals are retained in these in-memory collectors. Payload contents, tickets, secrets, and other user data are not retained or logged by the metrics. Byte totals indicate serialized/input-output volume, not the content or meaning of a payload. Because observations are aggregate-only and in memory, they do not provide per-call payload inspection, persistent history, or a built-in UI/CLI for viewing results.
