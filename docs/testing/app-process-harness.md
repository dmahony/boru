# Multi-process application harness status

`tests/support/app_process.rs` provides an owning subprocess wrapper for Tauri and Iced peer labels. Each `spawn` creates a fresh temporary profile, passes it as `BORU_DATA_DIR`, captures stdout/stderr concurrently, and reaps the child on explicit shutdown or drop. `wait_ready` requires a caller-supplied exact stdout line; a live process alone is not semantic readiness. Arguments are passed to `exec` directly, not through a shell. The support test uses shell commands only as deterministic stand-ins, and verifies independent profiles, readiness, output, and child shutdown.

## Current limits (not app workflow acceptance)

- The wrapper launches a supplied executable, but production Tauri and Iced startup do not share an external process-control API or readiness marker. Tauri diagnostics are gated IPC and cannot be driven by this generic Rust harness as an IPC client; `tauri::test::mock_builder` is in-process. Iced's GUI test-action/MCP endpoint requires a running GUI and MCP client; no shared client/rendezvous fixture joins the process supervisor to its app update path.
- Setting `BORU_DATA_DIR` does not prove a given binary honors it. Callers must confirm its profile configuration before asserting isolation.
- `std::process::Child` has no portable graceful-signal API. `shutdown` force-terminates and reaps; it does not test graceful application shutdown.
- The supervisor has no recipient durable-state query or peer acknowledgement. Tests need authenticated typed app observation plus real delivery paths; raw database access would not prove delivery.
- This harness test does not claim direct messaging, file transfer, offline mailbox, companion, tunnel, mixed Tauri/Iced, or mixed-version production executable coverage. Those require workflow controls/observers and fixtures; protocol/model fixtures are not substitutes for independently launched apps.

## Interoperability coverage inventory

`tests/test_app_process_harness.rs` covers only the runnable harness row: separate child processes receive isolated temporary profiles, emit a caller-defined readiness marker, expose captured output, and are reaped on shutdown. Its child commands are shell stand-ins, not Boru peers, so it provides no networking or delivery evidence.

| Combination / workflow | Status | Exact missing prerequisite |
| --- | --- | --- |
| Tauri sender → Iced recipient; Iced sender → Tauri recipient | Unsupported; not claimed by tests | The process harness accepts arbitrary executables and arguments but no shared typed controller connects it to the app workflows. The Tauri diagnostics server exposes no authenticated callable DM/group send command and no peer-owned receipt/history read command. Iced has `GuiTestCommand`/`--enable-gui-test-actions` through its GUI MCP endpoint, but no process-harness MCP client/rendezvous fixture, and its `GuiTestCommand` does not expose a delivery acknowledgement plus durable-recipient-state query. |
| Mixed-version executable peers (either direction) | Unsupported; not claimed by tests | There are no pinned old-version executable artifacts or versioned app-process fixtures in this repository/harness. `tests/test_required_matrix.rs::mixed_version_old_client_still_chats` is a protocol/runtime simulation, not two separately launched versioned applications, and cannot prove recipient persistence or acknowledgements. |
| Application-level direct message, room message, file transfer, offline mailbox, companion, or tunnel between these processes | Unsupported; not claimed by tests | No shared cross-application callable workflow controller and authenticated recipient-side acknowledgement + durable-state observer exists for these workflows. Tauri's `tauri::test::mock_builder` is in-process; Iced GUI actions are UI-path commands and do not by themselves prove recipient persistence. Raw SQLite/fixture writes are not valid delivery evidence. |

Do not turn these rows green based on UI state, emitted action markers, simulated protocol peers, or test-fixture database writes. Promote a row only after independently launching both production app processes, driving the real workflow via typed controls, and reading the acknowledgement and persisted recipient outcome through an authenticated application-level observer. No production networking, crypto, identity, or stored-user-data semantics are changed by this inventory.
