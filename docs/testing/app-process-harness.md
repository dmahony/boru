# Multi-process application harness status

`tests/support/app_process.rs` provides an owning subprocess wrapper for Tauri and Iced peer labels. Each `spawn` creates a fresh temporary profile, passes it as `BORU_DATA_DIR`, captures stdout/stderr concurrently, and reaps the child on explicit shutdown or drop. `wait_ready` requires a caller-supplied exact stdout line; a live process alone is not semantic readiness. Arguments are passed to `exec` directly, not through a shell. The support test uses shell commands only as deterministic stand-ins, and verifies independent profiles, readiness, output, and child shutdown.

## Current limits (not app workflow acceptance)

- The wrapper launches a supplied executable, but production Tauri and Iced startup do not share an external process-control API or readiness marker. Tauri diagnostics are gated IPC and cannot be driven by this generic Rust harness as an IPC client; `tauri::test::mock_builder` is in-process. Iced's GUI test-action/MCP endpoint requires a running GUI and MCP client; no shared client/rendezvous fixture joins the process supervisor to its app update path.
- Setting `BORU_DATA_DIR` does not prove a given binary honors it. Callers must confirm its profile configuration before asserting isolation.
- `std::process::Child` has no portable graceful-signal API. `shutdown` force-terminates and reaps; it does not test graceful application shutdown.
- The supervisor has no recipient durable-state query or peer acknowledgement. Tests need authenticated typed app observation plus real delivery paths; raw database access would not prove delivery.
- This harness test does not claim direct messaging, file transfer, offline mailbox, companion, tunnel, mixed Tauri/Iced, or mixed-version production executable coverage. Those require workflow controls/observers and fixtures; protocol/model fixtures are not substitutes for independently launched apps.

## Workflow acceptance gaps (verified source surface)

The three requested workflows are not callable through independent production app processes in this checkout. The missing interfaces are specific:

| Workflow | Available non-app test | Missing app-process control/observation |
| --- | --- | --- |
| Offline relay | `tests/test_offline_delivery_integration.rs` exercises mailbox/outbox storage and injected relay fallback; it is fixture-level. | No authenticated test IPC/CLI to trigger an offline DM via a sender runtime, observe recipient inbox acceptance/ack, or query recipient durable conversation state. Tauri `diagnostics-test` only exposes `test_diagnostics_ping`; Iced `--enable-gui-test-actions` has no process harness command for this workflow. |
| Companion | `tests/companion_protocol_compat.rs` checks protocol compatibility, not two running app instances. | No app-process fixture to pair/register a companion, submit a companion request, and inspect acknowledgement plus recipient's persisted companion change sequence. |
| Secure tunnel | `tests/tunnel_reconnect.rs` drives core tunnel endpoints/protocol and validates wire enrollment/reconnect. | No app-process control command to create an app-owned tunnel, enroll a second app, open/verify the forwarded service, and inspect persisted enrollment state. Tauri's existing `tunnel_ipc` commands lack an external process IPC client in this harness; Iced GUI actions are not connected to peer rendezvous/readback. |

These rows are **unsupported for app-process acceptance**, not claims that the underlying protocol is absent. Do not promote the listed fixture/core tests to app-process PASS. Implementing the needed controls requires explicit typed, authenticated test-only actions and readback (per `docs/tauri-authenticated-diagnostics-test-contract.md`); it must not expose raw DB/filesystem/key access or change production workflow semantics. `BORU_DATA_DIR` is passed by the harness but the production launch paths do not establish that both frontend binaries honor it.
