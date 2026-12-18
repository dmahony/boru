# Iced peer messaging acceptance-test gaps

Status of the independent-peer acceptance matrix after the two-real-process run
recorded in `tests/artifacts/t_9ddb8ec5-independent-peer-acceptance.json` (this
branch's own observed DEBSRV run; the earlier sibling run for task `t_412d34ea`
is `tests/artifacts/t_412d34ea-independent-peer-acceptance.json`). Raw evidence
for every step below is in that file (RPC calls, hashes, byte counts, node ids,
data roots, ports). Both files are ignored by git — they are run artifacts, not
reviewed sources.

Harness and controls in this worktree:

- `tests/support/app_process.rs` — `AppProcess` (distinct disposable profile
  roots, captured output, `reopen` on the *same* root) and `McpClient`
  (bounded, loopback-only JSON-RPC: friend request/accept/open-friend-chat,
  conversation open, composer, share/grant/catalogue/download, message store,
  delivery telemetry, download status, outbox status, pending friend requests).
- `src/diagnostics/gui.rs::GuiTestCommand` — `TestSendFriendRequest`,
  `TestAcceptFriendRequest`, `TestOpenFriendChat`, all dispatched to the same
  `AppMessage` handlers the UI buttons emit.
- `src/bin/boru/mcp_server.rs::boru_get_pending_friend_requests` — read-only
  observer of the live `FriendRequestStore` (pending requests addressed to the
  local identity).
- `src/bin/boru/mcp_server.rs::handle_get_iced_state` — publishes the live
  snapshot's `active_screen`, `active_room`, `conversation_count`,
  `neighbor_count`, `direct_peer_count`, plus the tunnel projections
  `shared_tunnels`, `received_tunnels`, and `pending_tunnel_request_ids`
  (read-only; no capability or key material).
- `src/bin/boru/mcp_server.rs::boru_get_friend_status` — read-only view of the
  persisted friend records (relationship, mailbox key presence/identity,
  direct conversation topic, known address count).
- `src/bin/boru/mcp_server.rs::boru_get_dm_status` — read-only view of the
  durable direct-message rows for one peer conversation: plaintext, message id,
  acknowledgement flag, pending mailbox envelope id, and the sender outbox row
  (`status`, `attempts`, `last_error_code`, `next_attempt_at_ms`) via
  `src/storage/conversation.rs::outbox_row_for_observer`.
- `src/bin/boru/mcp_server.rs::boru_get_mailbox_status` — read-only view of the
  durable recipient `MailboxStore` (accepted envelope ids, sender, recipient,
  created-at, version). Loads from the isolated data directory without
  mutating or persisting it.
- `src/diagnostics/gui.rs::GuiTestCommand` tunnel controls —
  `TestShareTunnel`, `TestAcceptTunnelRequest`, `TestDisconnectReceivedTunnel`,
  `TestStopSharingTunnel`, dispatched to the production
  `ConfirmShareLocalService` / `AcceptTunnelRequest` /
  `DisconnectReceivedTunnel` / `StopSharingTunnel` handlers; identifiers and
  the non-zero port are validated before dispatch.

## Verified: Iced → Iced direct-topic message

Two independently launched `boru` processes (distinct `--data-dir` roots,
distinct UDP bind ports, distinct loopback MCP ports, `--no-dht --no-relay`,
private Xvfb) completed:

1. A sent a real signed friend request; B's read-only observer returned its
   actual pending request id (`<requester8>:<recipient8>:<nonce>`); B accepted
   through the normal handler.
2. Both processes opened the same deterministic direct topic through normal
   handlers (`boru_gui_open_conversation` on A; `TestOpenFriendChat` +
   `boru_gui_open_conversation` on B — B's accepted-friend sidebar row emits
   `AppMessage::OpenFriendChat`), and each reported `neighbor_count = 1` with
   the same `active_room`.
3. A sent a unique marker through the normal composer. The recipient's
   `boru_get_message_store` row matched by body marker, sender, topic, and
   message hash. B sent a unique marker back; A's store row matched the same
   way (reverse direction verified).

Not verified, with source evidence:

- **Sender-side `DiagnosticEventKind::AckReceived`** is not produced by this
  path. `AckReceived` is recorded only by `src/store/outbox.rs::mark_acked`,
  which is reached only from `src/bin/boru/app/chat.rs`
  `InboxEvent::AckReceived` → `Storage::process_outgoing_ack` — i.e. the
  encrypted mailbox/offline delivery path. The normal direct-conversation
  composer path is `src/application_commands.rs::send_message` →
  `src/application_service.rs::ConversationApplicationService::send_text` →
  gossip broadcast; it records `MessageQueued`/`MessageSent` (durable outbox
  row `delivery_state = sent`) but never `AckReceived`. `boru_get_outbox_status`
  and both topic-filtered and unfiltered `boru_get_delivery_telemetry`
  responses contained no `ack_received` entry for the marker hash in either
  direction.
- The mailbox ACK route could not be exercised through a registered normal
  control: `/whisper <peer> <text>` through the composer only queues to the
  durable outbox when `WhisperHandle::send_dm` fails **and** the friend record
  carries a mailbox key (`src/bin/boru/app/chat.rs`, `/whisper` branch). With
  the recipient process stopped, the send did not enqueue
  (`boru_get_outbox_status` `queued_count = 0`), so no signed mailbox ACK was
  produced. Adding a production control for that path is out of scope.

## Verified: Iced → Iced file transfer

The same two processes exercised the existing controls:

- A `TestShareFile` (absolute path) → `boru_get_local_shared_files` row with
  `content_hash`;
- A `boru_grant_file_read_access` for B's node id;
- B `boru_browse_peer_catalogue` returned the file;
- B `boru_download_file` → `download_id`, and
  `boru_get_download_status` reached `state = "complete"` with
  `bytes_downloaded` equal to the fixture length and the same `content_hash`;
- after B was terminated and relaunched on the same data root, the download row
  still reported `complete`.

The receiver's acknowledgement here is its own durable download row
(`boru_get_download_status`) plus the completed persisted state; there is no
sender-visible signed file ACK in the protocol
(`src/file_offer_protocol.rs::FileOfferCompletion` is sender→receiver;
`FileOfferResponse` is Header/Error). That sender-visible ACK row remains
NOT VERIFIED.

All supported rows above are produced without seeding or editing SQLite and
without fabricated receipts or message rows.

## Process probe history (kept for context)

An earlier probe (2026-12-13) launched two processes and timed out joining the
lobby, and a later direct-address probe registered addresses and queued
`boru_gui_open_conversation` but observed `active_room_count:0`. Those failures
were because `boru_get_node_status.active_rooms` only reflects
`DiagnosticEventKind::RoomJoined`, and because the recipient side had no
conversation entry until `OpenFriendChat`/`ConversationInvite` ran. The current
run fixes both by driving the real friend accept + `OpenFriendChat` handlers and
observing the live Iced snapshot (`boru_get_iced_state`) instead.

## Unsupported / NOT VERIFIED matrix

| Combination/workflow | Status | Exact boundary and missing proof |
|---|---|---|
| Iced→Iced direct-topic message delivery | VERIFIED | Two independent processes, real friend accept, same direct topic with a live neighbor on both sides, unique markers persisted on the peer in both directions (`tests/artifacts/t_9ddb8ec5-independent-peer-acceptance.json`). |
| Iced→Iced sender-side protocol ACK | NOT VERIFIED | `AckReceived` exists only on the mailbox/outbox path (`src/store/outbox.rs::mark_acked` ← `src/bin/boru/app/chat.rs` `InboxEvent::AckReceived` ← `Storage::process_outgoing_ack`). The direct-topic composer path (`src/application_commands.rs::send_message` → `src/application_service.rs::ConversationApplicationService::send_text`) broadcasts over gossip and records no `AckReceived`. No registered control queues a `/whisper` DM to the durable outbox when the peer is reachable. |
| Iced→Iced file transfer | VERIFIED | Share/grant/catalogue/download + `boru_get_download_status` complete with matching byte count and content hash + reopen readback. |
| Iced→Iced sender-visible file ACK | NOT VERIFIED | `src/file_offer_protocol.rs::FileOfferCompletion` is sender→receiver, `FileOfferResponse` is Header/Error; no reverse signed ACK is exposed by any registered observer. |
| Offline relay / mailbox across app processes | FLAKY (2 pass / 5 fail) — NOT VERIFIED | Controls/observers now exist (stop recipient → `/whisper` durable enqueue → restart recipient → `boru_get_mailbox_status` entry → `boru_get_dm_status` ack → reopen readback). Two DEBSRV runs completed every step (10:12 and 10:26 evidence: `brt063-offline-evidence.json`, `brt063-offline-evidence-diag.json`). Five runs failed at the sender-ack step with the recipient entry already durable, including a 2026-12-18 run that queued three independent DMs and observed three durable recipient entries with zero acknowledgements across six outbox attempts per row. Root cause is a production networking race: `src/inbox.rs:958-984` (`send_deliver`) and `src/inbox.rs:988-1010` (`send_ack`) finish the QUIC send stream and return/drop the `Connection` without waiting for the peer; `InboxProtocol::accept` (`src/inbox.rs:595-617`) runs the `authorization_fn` lookup (`src/inbox.rs:599-612`, wired at `src/bin/boru/main.rs:1216` to `FriendsStore::load_from_sqlite`) before `connection.accept_bi()` (`src/inbox.rs:617`), so on loopback the close wins (~0.25–2 ms, `ApplicationClosed code 0`, no `AckReceived`). Every outbox retry repeats the same race. Fixing inbox connection lifetime is production networking work outside this card; the test is a reproducer and is excluded from the required CI gate. |
| Companion app-process pairing/relay | NOT VERIFIED | `tests/companion_protocol_compat.rs` covers the wire protocol only. Production app wiring is missing: `src/bin/boru/main.rs:1289-1305` constructs `CompanionProtocolHandler::new(CompanionPolicy::new(), COMPANION_DEFAULT_ENABLED)` (`COMPANION_DEFAULT_ENABLED = false`) with neither `with_link_manager` nor `with_store` (both builders exist at `src/companion_protocol.rs:556` and `:635`), and the Iced companion UI (`src/bin/boru/app/settings.rs:217-261`, `AppMessage::ToggleCompanion`/`CompanionLinkDevice`) only mutates local settings state (`companion_enabled`, `companion_qr`) without registering invitations, claims, or approvals with the handler. No production app-process pairing control or persisted companion-sequence observer exists. |
| Secure tunnel across app processes | VERIFIED (live bytes + state readback); restart durability NOT VERIFIED | `two_iced_processes_secure_tunnel_bytes_and_state` on DEBSRV (2026-12-18, 6.18 s, `brt063-tunnel-evidence.json`): two real Iced peers, friend accept, A shares a loopback echo target through `ConfirmShareLocalService`, B observes the offer in `received_tunnels` (no capability material), accepts via `TestAcceptTunnelRequest` → listener `127.0.0.1:33785` connected, bytes round-trip through the tunnel (30-byte marker echoed), A snapshot shows `status: Connected`, `active_connections: 1`, cleanup disconnects/stops both sides, reopen readback shows empty in-memory tunnel state. Iced tunnel definitions and received offers are in-memory only, so restart durability is NOT VERIFIED. |
| Tauri→Tauri DM and file | NOT VERIFIED | `desktop/src-tauri/src/lib.rs:118-136` registers only bootstrap/room/file-page projections, `get_app_snapshot`, `replay_ui_events`, `diagnostics-test` commands, `tunnel_ipc::{tunnel_list,scan_local_services,revoke_tunnel}`, `list_rooms`, `send_message`, `mark_read`, and `open_room`. `send_message` (`desktop/src-tauri/src/lib.rs:195-237`) admits via `runtime.application_commands().send_message` and broadcasts on the room sender (`room_sender_session().broadcast(conversation_id, ...)`), which is the room multicast path, not a recipient-directed friend DM/ACK path; the `media_*` commands (`desktop/src-tauri/src/lib.rs:541-575`) only stage/read IPC bytes in private handles. No Tauri command exists for friend request/accept, direct-conversation DM delivery/acknowledgement, or peer file offer/accept/download, and no test-only wrapper can wrap a production path that does not exist. |
| Tauri→Iced and Iced→Tauri | NOT VERIFIED | Each direction requires the missing Tauri process DM/file controls above; only the Tauri readiness/snapshot/event-cursor process slice is verified. Tunnel sharing/acceptance is Iced-only (`GuiTestCommand::{TestShareTunnel,TestAcceptTunnelRequest}`); Tauri exposes only `tunnel_list`/`scan_local_services`/`revoke_tunnel` (`desktop/src-tauri/src/tunnel_ipc.rs:17-50`). |
| Tauri real-process readiness/snapshot/event cursor | VERIFIED (separate processes) | `scripts/tauri_diagnostics_acceptance.py` on DEBSRV (2026-12-18, `brt063-tauri-evidence.json`, application sha256 `9de5b788…`): two isolated `boru-desktop --features diagnostics-test` processes under `tauri-driver` + `WebKitWebDriver` with distinct temporary profiles and fresh 256-bit per-process tokens. Missing/empty/wrong token rejected; `create_identity` produced distinct 64-hex identities; authenticated `test_diagnostics_ping` → `ok`; `test_diagnostics_snapshot` returned cursor `{epoch, revision}`; bounded `test_diagnostics_replay_ui_events` accepted `limit: 64` and rejected `0`/`257`; sessions/profiles/drivers cleaned up. This slice does not cover DM/file workflows. |
| Mixed-version application executables | FIXTURE ADDED; NOT RUN | `old_and_new_iced_executables_exchange_message_and_file_with_reopen` in `tests/test_two_peer_acceptance.rs` requires explicit `BORU_OLD_BIN`, `BORU_NEW_BIN`, `BORU_OLD_REVISION`, and `BORU_NEW_REVISION`; it asserts distinct declared revisions and SHA-256 hashes before launching old A/new B and reopening B with the new executable. DEBSRV check 2026-12-18: `work-target-1/debug/boru` (2026-12-15, sha256 `1daf0d96…`) embeds `build_sha = fe7e2622a`, but that commit is absent from the repository object database (`git cat-file -t fe7e2622a…` fails locally and over `git ls-remote`), its rsync'd work-1 checkout is missing parent `f66ad4d79` and is dirty (`src/bin/boru/app.rs`, `src/store/tests.rs`); `work-target-0`, `work-target-2`, `work-target-3`, and `work-target-8` report `build_sha = unknown` (the rsync'd worktree `.git` pointer target does not exist on DEBSRV, so `build.rs` cannot resolve HEAD, and `--data-dir <tmp> support-bundle` reports `unknown`). No earlier executable with verified source revision provenance exists, so the mixed-version row remains NOT RUN. Do not treat the fixture or same-version run as mixed-version evidence. |

## Continuation checkpoint (DEBSRV, 2026-12-18)

Binary: `/media/4TBA/boru-build/work-target-3/debug/boru` sha256
`dc00320f4cace5671f34cfc076ffd315ef9d00548652824c2d09bf145f51316d`.

| Command | Result |
|---|---|
| `rb test --locked --features gui --test test_two_peer_acceptance --no-run` | PASS — all live fixtures compile (including the mixed-version fixture). |
| `rb test --locked --features gui --test test_app_process_harness` | 6 passed, 0 failed. |
| `rb test --locked --features gui --lib -- diagnostics::tests::test_gui_test_command_json_roundtrip diagnostics::tests::test_tunnel_test_actions_validate_identifiers_and_port diagnostics::tests::test_friend_request_test_actions_validate_real_and_unsafe_ids` | 3 passed, 0 failed (tunnel command round-trip, zero-port/unsafe-id rejection). |
| `rb test --locked --features gui --test test_security` | 8 passed, 0 failed (snapshot still carries no secret fields). |
| DEBSRV `two_iced_processes_secure_tunnel_bytes_and_state --ignored --exact` | **1 passed, 0 failed (6.18 s)** — see tunnel row. Evidence `/media/4TBA/boru-build/brt063-tunnel-evidence.json`. |
| DEBSRV `two_iced_processes_offline_relay_mailbox_ack_with_reopen --ignored --exact` | **FAIL (observed 2026-12-18, 567.31 s)** for the three-DM reproducer: recipient accepted 3 durable `MailboxStore` entries (`entry_count = 3`) and the sender outbox retried each row 6 times, yet every sender DM row stayed `acknowledged = false` (no `AckReceived`). Root-cause anchors in the offline-relay row above. Evidence `/media/4TBA/boru-build/brt063-offline-evidence-live.json`. Earlier same-branch runs at 10:12 and 10:26 completed the full enqueue → durable inbox → sender ack → reopen flow (evidence `brt063-offline-evidence.json`, `brt063-offline-evidence-diag.json`). A second three-DM run (`brt063-offline-evidence-live2.json`, 150 s wait, 294.78 s) also failed with 2 durable recipient entries and 5 outbox attempts per row and no acknowledgement. Cumulative DEBSRV register: 2 pass / 5 fail. |
| DEBSRV `scripts/tauri_diagnostics_acceptance.py` (two isolated Tauri processes) | **PASS** — evidence `/media/4TBA/boru-build/brt063-tauri-evidence.json`. |
| Evidence binary | `/media/4TBA/boru-build/work-target-3/debug/boru` sha256 `dc00320f4cace5671f34cfc076ffd315ef9d00548652824c2d09bf145f51316d`. |
| DEBSRV mixed-version provenance check | `work-target-0/2/3/8` binaries embed `build_sha = unknown`; `work-target-1` (2026-12-15, sha256 `1daf0d96…`) embeds `fe7e2622a`, which is not present in the repository object database and its `work-1` checkout is missing parent `f66ad4d79` and dirty. No provenance-verified earlier executable exists; mixed-version remains NOT RUN. |
| `git diff --check` | clean. |

CI lane: `.github/workflows/tests.yaml` `peer-integration` now runs the
two-process message/file/reopen and secure-tunnel acceptance tests explicitly
(`--ignored --exact`), and uploads both evidence files. The offline relay
reproducer and the mixed-version fixture are excluded from the required lane
(flaky production race / missing provenance-verified old binary). The branch
`wt/t_9ddb8ec5` was pushed to `origin` at `6f8a850ca` and the `Beta Rust`
workflow was dispatched as observed run
`50195160726` (`https://github.com/dmahony/boru/actions/runs/50195160726`).
Observed result: **FAIL** — the `Peer integration` job failed at step 4
(`cargo test --locked --test test_peer_chat_e2e --features net,test-utils`)
because `RUSTFLAGS=-Dwarnings` turned pre-existing dead-code warnings in
`boru-core` bin `boru` into 250 compile errors (exit 101); all later steps,
including the new app-process acceptance steps, were skipped. The
`Tests (ubuntu-latest, beta, none)` job also failed at `build tests`. The
previous observed run `49440622522` failed at the same peer-integration step.
No green CI run exists; VM evidence below is the only observed run evidence
for the new acceptance tests.

Absence of a control is never reported as a pass.

## Current continuation checkpoint (DEBSRV, 2026-12-17)

- Feature-enabled Tauri desktop executable built successfully with
  `rb build --locked --manifest-path desktop/src-tauri/Cargo.toml --features diagnostics-test --bin boru-desktop`.
- Installed `tauri-driver` 2.2.0 on DEBSRV and exercised the feature-enabled
  Tauri application as a real WebDriver-launched process using an isolated
  `HOME`/XDG profile and a fresh 256-bit `BORU_TEST_DIAGNOSTICS_TOKEN`. The
  normal `create_identity` command created an identity only in that temporary
  profile. Real local Tauri IPC rejected missing and wrong tokens (`unauthorized`),
  accepted the correct token (`ok`), returned the production snapshot plus an
  event cursor (`revision: 0`), and replayed from that cursor (`events`, empty
  page, `hasMore: false`). This verifies the real-process readiness/snapshot/
  cursor slice. The app and driver were terminated and the profile path is
  disposable; no data or token was copied into the repository.
- A previous attempt returned `runtime unavailable` because a fresh Tauri profile
  does not start a runtime until identity creation. The verified run explicitly
  used the production `create_identity` operation first, then bounded IPC calls.
- The existing `tauri::test::mock_builder` tests remain the feature-off absence
  and direct pagination-unit checks; no `diagnostics-test` command is registered
  when the feature is omitted.
- Refreshed the Iced two-process direct-message/file/reopen test over DEBSRV.
  The first exact run failed at the existing live-neighbor readiness assertion
  (`neighbor_count: 0`); immediate exact retry passed **1/1** in 13.15s. Keep the
  failed attempt visible as a flaky observation, not as a passing result.

## Focused test record (DEBSRV, this worktree, observed)

| Command | Result |
|---|---|
| `rb test --features gui --test test_app_process_harness -- --nocapture` | **6 passed, 0 failed** — bounded MCP mock transport, pending-request observer payload, typed friend controls, process isolation/lifecycle (`app_process::tests::*`). |
| `BORU_BIN=/media/4TBA/boru-build/work-target-3/debug/boru BORU_EVIDENCE=… cargo test --features gui --test test_two_peer_acceptance -- --ignored --nocapture --test-threads=1` | **1 passed, 0 failed (7.22 s)** — the real two-process workflow: friend accept with receiver-owned pending id → same direct topic, `neighbor_count = 1` on both → bidirectional composer messages persisted on the peer with matching `msg_hash` → file transfer `complete` (2910/2910 bytes, hash match) → identity-preserving reopen with the message row and download row intact. Evidence: `tests/artifacts/t_9ddb8ec5-independent-peer-acceptance.json`. |
| `rb test --features gui --lib -- diagnostics::tests::test_friend_request_test_actions_validate_real_and_unsafe_ids diagnostics::tests::test_gui_test_command_json_roundtrip` | **2 passed, 0 failed** (real request-id format accepted; path/space/control ids rejected; JSON round-trip including the new test actions). |
| `rb test --features gui --test test_two_peer_acceptance --no-run` (current source; DEBSRV `work-3`, target `work-target-3`; source test hash `8a2eb0e68feb55db0bd0095cd603babefaad7e72d7d5926dc833411989557495`) | **PASS** — test binary compiled, including the opt-in mixed-version fixture. Remote source file SHA-256 matched the local file before the run. |
| Same-version live run from the matching remote checkout with `BORU_BIN` and `BORU_EVIDENCE` exported inside the DEBSRV shell | **1 passed, 0 failed (12.53 s)** — normal two-process message/file/reopen acceptance; this is not a mixed-version result. |
| Refresh run on DEBSRV (2026-12-16): `two_iced_processes_exchange_message_and_file_with_reopen -- --ignored --exact` with `BORU_BIN`, `BORU_EVIDENCE`, and `CARGO_TARGET_DIR` set in the remote shell | **1 passed, 0 failed (12.74 s)** — fresh two-process DM/file/reopen verification. A preceding broad `--ignored` invocation also selected the mixed-version test (which correctly stopped at its missing `BORU_OLD_BIN` precondition) and had one transient no-neighbor assertion; this exact focused retry passed. Mixed-version remains NOT RUN. |
| `rb test --quiet --features gui --test test_app_process_harness -- --nocapture` (DEBSRV refresh) | **6 passed, 0 failed (6.01 s)**. |
| `rb test --features gui --test test_two_peer_acceptance --no-run` (DEBSRV refresh) | **PASS** — both executable acceptance tests compile. |
| `git diff --check` | clean (DEBSRV task worktree). |
| `git diff --check` | clean |


CI lane: `.github/workflows/tests.yaml` (`peer-integration`) gained
`cargo test --locked --features gui --test test_app_process_harness`. The live
two-process test stays `#[ignore]`d there because it needs a built `boru` binary
and Xvfb; its observed run is the VM record above. No CI run has been observed
for this branch — do not claim one.

The live run used a private Xvfb display (`:312`) and distinct loopback MCP/UDP
ports per process; no existing Xvfb/WebDriver session was touched, and both peer
processes were terminated afterwards.
