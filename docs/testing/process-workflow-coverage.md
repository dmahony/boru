# Process-level workflow integration coverage

This inventory distinguishes independent-process transport tests from app-process workflow coverage. The `test_peer_chat_e2e` suite launches separate child processes with isolated temporary data directories, but those children run a helper mode inside the test executable; they are not the Tauri or Iced application. It currently verifies signed gossip delivery, read-receipt acknowledgement, SQLite recipient persistence/deduplication, and three-peer fan-out. It does **not** establish app UI or app command workflow coverage.

## Current evidence

| Workflow | Independent process evidence | Application-process evidence | Boundary / missing seam |
| --- | --- | --- | --- |
| Signed room messages + receipt | `tests/test_peer_chat_e2e.rs`: two- and three-child-process tests; recipient and receipt rows verified in SQLite | None | Test child starts Iroh/Gossip and `MessageStore` directly; it does not start `boru` or Tauri. |
| Direct messaging (Iced → Iced) | n/a | **Verified** by `tests/test_two_peer_acceptance.rs` (ignored, opt-in): two real `boru` processes, distinct `--data-dir` roots/ports, private Xvfb. Real signed friend request accepted through the normal handler using the receiver's own pending id, both peers on the same direct topic with a live gossip neighbor, and unique markers persisted in the peer's `message_store` in both directions (sender/topic/body/`msg_hash` matched through `boru_get_message_store`). | Controls: `GuiTestCommand::{TestSendFriendRequest,TestAcceptFriendRequest,TestOpenFriendChat}` (normal `AppMessage` handlers), `boru_get_iced_state` membership counters, `boru_get_pending_friend_requests` read-only observer. Sender-side `AckReceived` is still absent on this path (gossip broadcast records `MessageQueued`/`MessageSent` only) — recorded, never fabricated. |
| Direct messaging (Tauri, or mixed frontend) | Core/protocol and model-level tests exist | None | `desktop/src-tauri/src/lib.rs::send_message` is room gossip; `invoke_handler!` exposes no recipient-directed DM/ACK or peer file offer/accept/download. `diagnostics-test` supports authenticated ping + snapshot readback only; `tauri::test::mock_builder` is in-process only. |
| File transfer (Iced → Iced) | n/a | **Verified** by `tests/test_two_peer_acceptance.rs`: share → `boru_get_local_shared_files` hash → grant → peer catalogue → `boru_download_file` → `boru_get_download_status` `complete` with matching byte count and content hash, plus durable readback after the receiver process is terminated and relaunched on the same data root. | Sender-visible signed file ACK does not exist (`src/file_offer_protocol.rs::FileOfferCompletion` is sender→receiver; `FileOfferResponse` is Header/Error). Not reported as a pass. |
| File transfer (Tauri) | Existing core/catalogue/download tests | None | No Tauri app-process sender/receiver command for offer/accept/download with durable recipient metadata readback. |
| Offline relay/mailbox | Mailbox and offline delivery tests | None | No process harness seam to enqueue for a disconnected production recipient, reconnect that app process, observe acknowledgement, and query its durable inbox state. Concretely missing: a registered test-only control that reaches `WhisperHandle::send_dm`'s failure path (the `/whisper` branch only queues to the durable outbox when `send_dm` fails *and* the friend carries a mailbox key; with the recipient stopped `boru_get_outbox_status` stayed `queued_count = 0`) plus a recipient inbox/ack observer. Adding that production control is out of this card's scope. |
| Companion | `tests/companion_protocol_compat.rs` protocol compatibility fixture | None | No two-running-app companion/bridge process fixture or command channel to exercise the app's companion session and read back recipient state (no pairing/registration/request control, no persisted companion-sequence observer). |
| Secure tunnel | `tests/tunnel_reconnect.rs` exercises core tunnel APIs | None | No app-process command/observation interface to create/enroll/accept/open a tunnel and verify end-to-end bytes and recipient state; `desktop/src-tauri/src/tunnel_ipc.rs` has no external process IPC client in this harness and the Iced actions expose no rendezvous/readback. |
| Tauri ↔ Iced mixed app | No | Partial Iced seam exists | Iced now has an integrated process harness (`tests/support/app_process.rs`) with real peer rendezvous and recipient durable-state readback, but the Tauri side still has no peer/workflow controls, so neither direction can be driven. |
| Mixed-version applications | `mixed_version_old_client_still_chats` in `tests/test_required_matrix.rs` is a compatibility model | No | The test does not launch separately built old/new application executables; no versioned executable fixture/artifact pair is wired into the integration lane. |

## CI lane

### DEBSRV follow-up (task `t_eddc7dcc`, 2026-12-15)

Command (over `ssh debsrv`):
`cd /media/4TBA/boru-build/work-3 && BORU_BIN=/media/4TBA/boru-build/work-target-3/debug/boru cargo test --features gui --test test_two_peer_acceptance -- --ignored --nocapture --test-threads=1`
Result: **1 passed, 0 failed (6.26 s)**. This re-verifies only the existing
Iced→Iced direct-message/file/reopen workflow; it does not close the rows marked
NOT VERIFIED above. In particular, offline mailbox remains NOT VERIFIED because
`queue_outgoing_dm` is reached only if `FriendRecord.mailbox_public_key` is
`Some`. Tracing the test controls shows
`GuiTestCommand` has no typed whisper command. The composer controls can invoke
`/whisper`, but do not provision the required mailbox key; the app-process test
friend record has `mailbox_public_key: None` (`src/bin/boru/app.rs` test setup),
and the stopped-recipient probe observed `queued_count = 0`. Thus offline relay
remains NOT VERIFIED: no enqueue is fabricated and no production behavior is
changed. A future test-only key-provisioning seam must be justified against
normal friend lifecycle semantics before this can be exercised.
Companion pairing/request plus persisted sequence, tunnel enrolment/open/forwarded
bytes, Tauri and mixed-frontend commands, and versioned old/new executable peers
all remain NOT VERIFIED; none gained controls or process proofs in this run.

`.github/workflows/tests.yaml` (`peer-integration` job) runs the process-level gossip tests, the focused offline-delivery/tunnel/mixed-version-model/companion protocol fixtures, the authenticated Tauri `diagnostics-test` seam, the isolated app-process harness (`test_app_process_harness`), and the Iced build check. The real two-process acceptance test stays `#[ignore]`d in CI because it needs a built `boru` binary plus Xvfb; it is exercised on the VM instead (see `tests/iced_peer_acceptance_gaps.md`). A local invocation is not CI evidence; record a CI run URL or observed VM host/output separately when one is actually run.

## Safe next step

The Tauri `diagnostics-test` feature is opt-in/default-off and its IPC is token-authenticated. The newly added `test_diagnostics_snapshot` delegates to the ordinary runtime snapshot API; it does not expose raw database/filesystem access or modify networking, crypto, identity, or stored user data. The remaining acceptance requires extending that seam with typed, bounded workflow commands and recipient observations, integrating a real Tauri/Iced process supervisor with isolated profiles, and wiring those tests into a CI lane that can build the test-only Tauri feature. Until that exists, do not describe core/protocol fixtures as real mixed-app workflow acceptance.
