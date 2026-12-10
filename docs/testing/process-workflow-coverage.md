# Process-level workflow integration coverage

This inventory distinguishes independent-process transport tests from app-process workflow coverage. The `test_peer_chat_e2e` suite launches separate child processes with isolated temporary data directories, but those children run a helper mode inside the test executable; they are not the Tauri or Iced application. It currently verifies signed gossip delivery, read-receipt acknowledgement, SQLite recipient persistence/deduplication, and three-peer fan-out. It does **not** establish app UI or app command workflow coverage.

## Current evidence

| Workflow | Independent process evidence | Application-process evidence | Boundary / missing seam |
| --- | --- | --- | --- |
| Signed room messages + receipt | `tests/test_peer_chat_e2e.rs`: two- and three-child-process tests; recipient and receipt rows verified in SQLite | None | Test child starts Iroh/Gossip and `MessageStore` directly; it does not start `boru` or Tauri. |
| Direct messaging | Core/protocol and model-level tests exist | None | No app-process control protocol to submit a DM to a running peer, observe delivery/ack, and inspect recipient durable state. Tauri's `diagnostics-test` seam currently supports authenticated ping and snapshot readback only; it has no peer rendezvous or DM command. `tauri::test::mock_builder` is in-process only. |
| File transfer | Existing core/catalogue/download tests | None | No app-process sender/receiver command fixture that starts production app runtimes, drives an offer/accept/download, and verifies bytes plus durable recipient metadata. |
| Offline relay/mailbox | Mailbox and offline delivery tests | None | No process harness seam to enqueue for a disconnected production recipient, reconnect that app process, observe acknowledgement, and query its durable inbox state. |
| Companion | `tests/companion_protocol_compat.rs` protocol compatibility fixture | None | No two-running-app companion/bridge process fixture or command channel to exercise the app's companion session and read back recipient state. |
| Secure tunnel | `tests/tunnel_reconnect.rs` exercises core tunnel APIs | None | No app-process command/observation interface to create/enroll/accept/open a tunnel and verify end-to-end bytes and recipient state. |
| Tauri ↔ Iced mixed app | No | Partial Iced seam exists | Iced has an opt-in `--enable-gui-test-actions` action channel (`src/bin/boru/gui_test_actions.rs`, `src/bin/boru/main.rs`) that routes commands through the normal update path. It is not integrated into a process-spawning peer harness with deterministic rendezvous or recipient-side durable-state queries. Tauri's authenticated test-only IPC currently exposes only readiness and snapshot readback; no cross-frontend process supervisor/launch fixture exists. |
| Mixed-version applications | `mixed_version_old_client_still_chats` in `tests/test_required_matrix.rs` is a compatibility model | No | The test does not launch separately built old/new application executables. No versioned executable fixture/artifact pair is wired into the integration lane. |

## CI lane

`.github/workflows/tests.yaml` includes the current process-level gossip test and focused offline-delivery, tunnel, mixed-version-model, and companion protocol fixture commands. Those jobs are useful regression checks but do not satisfy the missing app-process matrix above. A passing local test invocation is not CI/VM evidence; record a CI run URL or observed VM host/output separately when one is actually run.

## Safe next step

The Tauri `diagnostics-test` feature is opt-in/default-off and its IPC is token-authenticated. The newly added `test_diagnostics_snapshot` delegates to the ordinary runtime snapshot API; it does not expose raw database/filesystem access or modify networking, crypto, identity, or stored user data. The remaining acceptance requires extending that seam with typed, bounded workflow commands and recipient observations, integrating a real Tauri/Iced process supervisor with isolated profiles, and wiring those tests into a CI lane that can build the test-only Tauri feature. Until that exists, do not describe core/protocol fixtures as real mixed-app workflow acceptance.
