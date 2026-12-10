# Multi-process application harness status

`tests/support/app_process.rs` provides an owning subprocess wrapper for Tauri and Iced peer labels. Each `spawn` creates a fresh temporary profile, passes it as `BORU_DATA_DIR`, captures stdout/stderr concurrently, and reaps the child on explicit shutdown or drop. `wait_ready` requires a caller-supplied exact stdout line; a live process alone is not semantic readiness. Arguments are passed to `exec` directly, not through a shell. The support test uses shell commands only as deterministic stand-ins, and verifies independent profiles, readiness, output, and child shutdown.

## Current limits (not app workflow acceptance)

- The wrapper launches a supplied executable, but production Tauri and Iced startup do not share an external process-control API or readiness marker. Tauri diagnostics are gated IPC and cannot be driven by this generic Rust harness as an IPC client; `tauri::test::mock_builder` is in-process. Iced's GUI test-action/MCP endpoint requires a running GUI and MCP client; no shared client/rendezvous fixture joins the process supervisor to its app update path.
- Setting `BORU_DATA_DIR` does not prove a given binary honors it. Callers must confirm its profile configuration before asserting isolation.
- `std::process::Child` has no portable graceful-signal API. `shutdown` force-terminates and reaps; it does not test graceful application shutdown.
- The supervisor has no recipient durable-state query or peer acknowledgement. Tests need authenticated typed app observation plus real delivery paths; raw database access would not prove delivery.
- This harness test does not claim direct messaging, file transfer, offline mailbox, companion, tunnel, mixed Tauri/Iced, or mixed-version production executable coverage. Those require workflow controls/observers and fixtures; protocol/model fixtures are not substitutes for independently launched apps.
