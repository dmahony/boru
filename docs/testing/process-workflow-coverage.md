# Process-level workflow integration coverage

This inventory distinguishes independent-process transport tests from app-process workflow coverage. The `test_peer_chat_e2e` suite launches separate child processes with isolated temporary data directories, but those children run a helper mode inside the test executable; they are not the Tauri or Iced application. It currently verifies signed gossip delivery, read-receipt acknowledgement, SQLite recipient persistence/deduplication, and three-peer fan-out. It does **not** establish app UI or app command workflow coverage.

## Current evidence

| Workflow | Independent process evidence | Application-process evidence | Boundary / missing seam |
| --- | --- | --- | --- |
| Signed room messages + receipt | `tests/test_peer_chat_e2e.rs`: two- and three-child-process tests; recipient and receipt rows verified in SQLite | None | Test child starts Iroh/Gossip and `MessageStore` directly; it does not start `boru` or Tauri. |
| Direct messaging | Core/protocol and model-level tests exist | None | No app-process control protocol to submit a DM to a running peer, observe delivery/ack, and inspect recipient durable state. The Tauri test support in `desktop/src-tauri/src/tests/common/mod.rs` uses `tauri::test::mock_builder` in-process; it is not a process launch fixture. |
| File transfer | Existing core/catalogue/download tests | None | No app-process sender/receiver command fixture that starts production app runtimes, drives an offer/accept/download, and verifies bytes plus durable recipient metadata. |
| Offline relay/mailbox | Mailbox and offline delivery tests | None | No process harness seam to enqueue for a disconnected production recipient, reconnect that app process, observe acknowledgement, and query its durable inbox state. |
| Companion | `tests/companion_protocol_compat.rs` protocol compatibility fixture | None | No two-running-app companion/bridge process fixture or command channel to exercise the app's companion session and read back recipient state. |
| Secure tunnel | `tests/tunnel_reconnect.rs` exercises core tunnel APIs | None | No app-process command/observation interface to create/enroll/accept/open a tunnel and verify end-to-end bytes and recipient state. |
| Tauri ↔ Iced mixed app | No | Partial Iced seam exists | Iced has an opt-in `--enable-gui-test-actions` action channel (`src/bin/boru/gui_test_actions.rs`, `src/bin/boru/main.rs`) that routes commands through the normal update path. This is not yet integrated into a process-spawning peer harness with deterministic rendezvous or recipient-side durable-state queries. Tauri `tauri::test::mock_builder` remains in-process test support; there is no equivalent documented external process workflow harness. |
| Mixed-version applications | `mixed_version_old_client_still_chats` in `tests/test_required_matrix.rs` is a compatibility model | No | The test does not launch separately built old/new application executables. No versioned executable fixture/artifact pair is wired into the integration lane. |

## CI lane

`.github/workflows/tests.yaml` includes the current process-level gossip test and focused offline-delivery, tunnel, mixed-version-model, and companion protocol fixture commands. Those jobs are useful regression checks but do not satisfy the missing app-process matrix above. A passing local test invocation is not CI/VM evidence; record a CI run URL or observed VM host/output separately when one is actually run.

## Safe next step

Add a test-only external command/control and observation seam to the application startup paths, feature-gated so normal builds are unchanged. It must permit isolated data roots and deterministic network rendezvous, expose workflow commands and recipient-side durable-state inspection, and be shared or explicitly adapted for Tauri and Iced. Until that seam exists, do not describe core/protocol fixtures as real mixed-app workflow acceptance. No networking, crypto, identity, or user-data behavior has been changed to produce this inventory.
