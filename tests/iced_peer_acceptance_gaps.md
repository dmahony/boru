# Iced peer messaging acceptance-test gaps

The existing Iced process harness cannot currently truthfully exercise DM/file receipt and restart acceptance. Do not treat the existing room test or UI snapshots as evidence for these workflows.

## Direct messages

- `tests/repro_two_iced_instances.rs::repro_two_peers_different_keys` runs two Iroh gossip peers in one Tokio test. `TestPeer` implements `ChatCallbacks`, and `handle_net_event` covers room gossip; it does not start two Iced `boru` processes, use separate data directories, or run the Whisper protocol.
- The process harness `scripts/e2e/brt028_driver.py` is room-oriented. Its room setup calls `seed_conversation()` to write directly to SQLite, which is disallowed for this acceptance. Its `peer_mcp` controls cover room bootstrap/open and composer operations, not DM addressing or a Whisper event receipt observer.
- Iced does call `WhisperHandle::send_dm` from the `/whisper <peer-key|friend-alias> <message>` command (`src/bin/boru/app/chat.rs`, send-command branch). Receive-side `WhisperEvent::Message` is decoded and appended via `entries_push` (`src/bin/boru/app/chat.rs`, WhisperEvent handler). There is no process-harness command to submit that app command, no protocol-level receiver acknowledgment observable through the harness, and no corresponding recipient DM history persistence/reload API in this receive path. UI presence alone is insufficient.

## File transfer

- Iced generic file send is implemented in `src/bin/boru/app/files.rs` (`ExecuteFileSend` / `FileOffer` path); direct download uses `download_file_offer_to_file_with_id` and publishes the reserved destination in the download completion path.
- `scripts/e2e/brt028_driver.py` has no file selection/offer acceptance command, receiver transfer acknowledgment observer, or persisted-download assertion. `tests/test_interrupted_transfer_harness.rs` covers transfer-state APIs in a test harness, not independently launched Iced app processes.
- Thus no current process fixture/API drives the real Iced sender through file offer, accepts/downloads on the separately launched Iced receiver, and verifies the resulting bytes after recipient restart. A valid extension needs explicit test-only app controls that dispatch through normal Iced command/update handlers, plus receiver-side transfer completion and durable-state observation; it must not seed SQLite or write the received file as a fixture.

## Available focused Iced test

The selected baseline `repro_two_peers_different_keys` is a real two-peer gossip test, but is not DM/file acceptance. Run with a nonempty exact selection as evidence that the Iced-feature test target builds and executes; do not claim it covers the gaps above.
