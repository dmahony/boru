# Friend lifecycle live-fixture evidence

**Current status: PARTIAL.** The latest fresh-build Boru GUI/IPC run below passed reciprocal discovery and the decline/accept lifecycle with cleanup. The historical baseline sections below describe earlier source trees. React/Tauri live E2E, block/JavaScript-bypass, DM, profile-edit, and SQLite close/reopen behavior remain **NOT VERIFIED**; do not claim downstream acceptance for those rows.

The baseline and failed-run sections below are retained as historical evidence. The fresh-build run at the end supersedes them for the Boru GUI/IPC lifecycle only; it does not establish React/Tauri WebDriver or restart-persistence acceptance.

## Source and build provenance

- Worktree: `/mnt/500/boru-kanban-repo/.worktrees/t_daae1749`, branch `wt/brt-prep-03`.
- Source commit: `0a4817f4337560b908f1517aebd225f83ce712ac`; worktree was clean at start and after checks (generated artifacts ignored).
- The DEBSRV build command was run locally from this exact worktree: `/home/dan/bin/rb build --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop` — exit **0**, `Finished dev profile` in 2m20s.
- RB synced to `/media/4TBA/boru-build/work-1`; direct remote SHA-256 comparisons matched local files:
  - `desktop/src-tauri/src/lib.rs`: `d77fd40a468b9838a3e3ccfc243e91873a2877078646a05a2c15dcaf954fdb44`
  - `desktop/src-tauri/src/identity.rs`: `5466006558f526f18080bd23822938e1aa4a863027e2ac690e3205f707640556`
  - `src/pairing_service.rs`: `a191a541413a54f703037047d465ed0a287c5766681fcfbd0cdb115ac94de613`
- Artifact: `/media/4TBA/boru-build/work-target-1/debug/boru-desktop`; SHA-256 `b1a3ac07012343925f5b92d516b87999bd1d7ea185aef23207214f6d53e1e68f`.
- These source-file hashes and successful build establish the compiled source snapshot for the inspected Tauri/core seams; they do not mean the app was launched or that live behavior was tested.

## Source-backed fixture limitations

- The required BRT-028 README, launcher, and driver were inspected. That fixture is room-specific and seeds a room catalog; it is not relationship acceptance.
- `desktop/src-tauri/src/lib.rs` currently handles request/accept/decline/block through local `RelationshipTransitions`; it does not send or receive signed lifecycle controls. `start_direct_message` only returns a topic string.
- `DesktopRuntime` exposes a `WhisperEvent` receiver but Tauri has no receiver consumer. Core `ContactAction` and `PairingService` seams exist; `accept_peer_invitation` needs a validated invitation, identity/address hints and store mutation, and its signed payload must be delivered by the caller. The current React typed-public-key request surface does not supply invitation address hints.
- `scripts/e2e/friend_lifecycle_two_peer.sh` currently starts one Tauri process plus an Iced/CLI peer; it selects ports but does not start/bind WebDriver. `friend_lifecycle_driver.py` references placeholder selectors and nonexistent friend-MCP controls. It is intentionally not runnable for acceptance. Do not set `BORU_FRIEND_E2E_ENABLED=1` to treat this scaffold as live coverage.

## Executed checks (this run)

- `cd desktop && pnpm test -- --run` — **13 files / 45 tests passed** (mocked/component evidence only).
- `cd desktop && pnpm typecheck` — passed.
- `cd desktop && pnpm build` — passed; Vite transformed 124 modules.
- `/home/dan/bin/rb test --lib pairing_service:: -- --nocapture` — **34 passed, 0 failed** (core unit tests, not integration).
- `/home/dan/bin/rb build --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop` — **exit 0**, with the provenance above.
- `git diff --check` — passed. No repository source files were modified.

## Acceptance rows

| Requirement | Result | Evidence / limitation |
|---|---|---|
| Two real isolated peers with unique roots and cleanup | NOT VERIFIED | Runner starts one desktop and one Iced peer, not two independently controlled Tauri peers; fixture not launched. |
| Request creation and accept/decline through real UI/IPC | NOT VERIFIED | Tauri commands are local-only; no signed control delivery/receive adapter. |
| Blocking and JS-originated bypass rejection against live state | NOT VERIFIED | No live dispatch; scaffold assertion is not backed by a working fixture. |
| DM start/send/delivery across peers | NOT VERIFIED | Tauri `start_direct_message` returns a deterministic topic only; no live delivery tested. |
| Profile edit persistence through React/Tauri and reopen | NOT VERIFIED | React/component and isolated storage tests are not live UI/IPC/reopen. |
| Reproducible DEBSRV live command with nonzero assertions | NOT VERIFIED | The DEBSRV build passed, but no live fixture command was run and no assertion artifact exists. |
| No established profiles/databases touched | VERIFIED | No Boru process was started and no profile/database was opened. |
| No identity/security policy changes | VERIFIED | No source changes were made. |

A successful build, core unit tests, or component tests do not satisfy the NOT VERIFIED live rows. No live cleanup claim is made because no application or driver was started.

## Latest two-peer run (task `t_6720d6cc`)

- Integrated source tree: `942108873fecbdd536356c10c4c2142ff3f5aa66`; fixture documentation commit: `26908f559f666fc633a355bb1e3d9575916dff5b`; lifecycle implementation commit: `e75c751409104878075e617b3c37e3699dbe2a39`.
- GUI binary build: `cargo build --features gui --bin boru` — **PASS**. Binary SHA-256: `0772f6a043da000489d8d3119e121821fdf662949b1052d5c2be9c1d56b5f9e7`.
- Fixture driver tests: `python3 -m unittest discover -s scripts/e2e -p 'test_friend_lifecycle_driver.py' -v` — **PASS, 6 selected**.
- Core tests: `cargo test --lib contact_control::tests -- --nocapture` — **PASS, 5 selected**; `cargo test --lib pairing_service::tests::sqlite_accept -- --nocapture` — **PASS, 3 selected**. These are unit tests, not live SQLite reopen evidence.
- Exact opt-in invocation: `BORU_FRIEND_E2E_ENABLED=1 TMPDIR=/home/dan/.hermes/profiles/codex-coder/cache/scratch/t_6720d6cc-tmp python3 scripts/e2e/friend_lifecycle_driver.py --boru-bin target/debug/boru --artifacts-dir /home/dan/.hermes/profiles/codex-coder/cache/scratch/t_6720d6cc-evidence --run-timeout 300`.
- The fixture launched **two fresh peers with distinct identities**. UI/IPC-driven discovery then failed: **peer A did not discover peer B**. Outcome: **FAIL before friend lifecycle**. Cleanup completed. Result artifact: `/home/dan/.hermes/profiles/codex-coder/cache/scratch/t_6720d6cc-evidence/friend-e2e-815ce2ffa66644c9b980cd88300820e3/result.json`.

| Latest-run behavior | Result | Detail |
|---|---|---|
| Distinct fresh peer startup | VERIFIED | Two fresh peers; distinct identities. |
| Initial discovery | FAIL | Peer A did not discover peer B; lifecycle stopped here. |
| Request/accept and request/decline over UI/IPC | NOT VERIFIED | Neither path was reached. |
| Signed control delivery in both directions | NOT VERIFIED | No live control exchange occurred. |
| Recipient SQLite close/reopen persistence | NOT VERIFIED | No recipient accept/reopen occurred; unit tests above are not live reopen evidence. |
| Cleanup | VERIFIED | Fixture cleanup completed after discovery failure. |

This run supersedes only the old statement above that the fixture was not launched: the earlier baseline checks and their outcomes remain historical. It does not establish live acceptance.

## Final local rerun (task `t_a784d29f`)

- Command: `BORU_FRIEND_E2E_ENABLED=1 TMPDIR=/home/dan/.hermes/profiles/codex-coder/cache/scratch/t_a784d29f-tmp python3 scripts/e2e/friend_lifecycle_driver.py --boru-bin target/debug/boru --artifacts-dir /home/dan/.hermes/profiles/codex-coder/cache/scratch/t_a784d29f-evidence --run-timeout 300`.
- Result: **FAIL before lifecycle**; two fresh distinct identities started, but peer A did not discover peer B. No request, accept, decline, signed control, or SQLite reopen was exercised. Cleanup completed.
- Binary SHA-256: `002045c103fd292d18cacf71f16f847525551ff129961219be8ab5c25d73b8ce`.
- Result artifact: `/home/dan/.hermes/profiles/codex-coder/cache/scratch/t_a784d29f-evidence/friend-e2e-2653803760ee4bb19b8c6b88db53b150/result.json`.
- This historical run used the pre-existing binary from before the source fast-forward. Its failure is not evidence against the integrated discovery fix; the fresh build and rerun below supersede it.
- A post-fast-forward attempt before rebuilding used the same pre-existing binary SHA and failed at discovery; its cleanup-complete artifact is `/home/dan/.hermes/cache/scratch/t-a784-live.4rhRib/friend-e2e-12910b6431ed4a88ba4f649a6abce1f8/result.json`. It also does not evaluate the integrated source and is superseded below.

## Latest fresh-build Boru GUI/IPC lifecycle run (task `t_a784d29f`)

- Worktree/branch: `/mnt/500/boru-kanban-repo/.worktrees/t_a784d29f`, `wt/t_a784d29f`.
- Integrated source tip: `36a14a0c36d74090af45f0dd025e7ba987a43ee4`, fast-forwarded from `5506cb80976cd25d4a5f69277ee67b72481b9f81`. The scoped delta is four files: `scripts/e2e/friend_lifecycle_two_peer.sh`, `src/bin/boru/main.rs`, `src/bin/boru/app/discover.rs`, and `src/bin/boru/app.rs`.
- Focused regression: `cargo test --features gui --bin boru app::tests::discovered_peer_update_is_visible_to_peer_diagnostics_without_claiming_connection -- --exact` — **1 passed, 0 failed**.
- GUI check: `cargo check --features gui --bin boru` — passed (existing warnings).
- Fresh GUI binary build: `cargo build --features gui --bin boru` — passed (existing warnings); binary SHA-256 `02a7ce48ba4ffcff84b27d4bb3e2e8e2101b2db7a73c8124dfbde727ac54f2ae`.
- Exact live command: `TMPDIR=/home/dan/.hermes/cache/scratch BORU_FRIEND_E2E_ENABLED=1 python3 scripts/e2e/friend_lifecycle_driver.py --boru-bin target/debug/boru --artifacts-dir /home/dan/.hermes/cache/scratch/t-a784-live-built.eOuz1f --run-timeout 300`.
- Result artifact: `/home/dan/.hermes/cache/scratch/t-a784-live-built.eOuz1f/friend-e2e-5a3f655f5e9f475b918c5bdbe4b3d9e6/result.json` — **PASS**, 19.891 seconds, `live_lifecycle_performed=true`, `cleanup_complete=true`; two fresh distinct peers.
- The 17 recorded steps include reciprocal discovery, B→A request/decline with delivery, A→B request/accept with delivery, and final friend state on both peers.
- This run exercises the real Boru GUI-test IPC/action queue and app update loop, not React/Tauri WebDriver. It does not test process restart/SQLite reopen, block or JavaScript-bypass rejection, DM delivery, or profile-edit persistence; those remain **NOT VERIFIED** for the downstream React/Tauri acceptance.
- All peers used task-owned disposable roots. The fixture reported complete cleanup; no established profile/database or unrelated process was used or stopped.

## Latest rerun after integration (task `t_a784d29f`)

- Source HEAD before evidence update: `c5a08aee82b7fdaa0e053c74d9bd475eaff34f41` (includes discovery diagnostic fix `36a14a0c36d74090af45f0dd025e7ba987a43ee4`).
- Focused regression: `cargo test --features gui --bin boru app::tests::discovered_peer_update_is_visible_to_peer_diagnostics_without_claiming_connection -- --exact` — **1 passed, 0 failed** (existing compiler warnings).
- Fresh GUI binary build: `cargo build --features gui --bin boru` — passed (existing compiler warnings); binary SHA-256 `0c20f4002582fd8c796a3bfe861686bd9ef596cc504ac230993a99f615587a94`.
- Exact live command: `TMPDIR=/home/dan/.hermes/profiles/codex-coder/cache/scratch/t_a784d29f-tmp BORU_FRIEND_E2E_ENABLED=1 python3 scripts/e2e/friend_lifecycle_driver.py --boru-bin target/debug/boru --artifacts-dir /home/dan/.hermes/profiles/codex-coder/cache/scratch/t_a784d29f-evidence --run-timeout 300` — **PASS**, 21.588 seconds; `live_lifecycle_performed=true`, `cleanup_complete=true`.
- Artifact: `/home/dan/.hermes/profiles/codex-coder/cache/scratch/t_a784d29f-evidence/friend-e2e-af50e9807fe044e482bdf50a14cf5da4/result.json`.
- Observed through the real GUI-test IPC/action queue: two distinct fresh peers, reciprocal discovery; B→A request and decline with both sides observing `Declined`; A→B request and accept with both sides observing `Accepted`; each final friend count is 1. The lifecycle used 17 steps and cleanup completed.
- This verifies the Boru GUI/IPC decline and accept flows only. React/Tauri WebDriver, SQLite close/reopen, block/JavaScript-bypass rejection, DM delivery, and profile-edit persistence remain **NOT VERIFIED**. No established profile/database or unrelated process was used or stopped.
- `python3 -m unittest discover -s scripts/e2e -p 'test_friend_lifecycle_driver.py' -v` — **6 passed**; `git diff --check` — passed.

## Local-only validation (task `t_f5243608`)

- Source under test: `/mnt/500/boru-kanban-repo/.worktrees/t_f5243608`, starting commit `b0374ab66fc86618c3f2c9e663fd5cfdbe37bfef`.
- No Boru app, browser/WebDriver, peer fixture, or DEBSRV command was started. These results are local component/unit/build checks only and do not satisfy live acceptance.
- `cd desktop && pnpm test` — **13 files / 47 tests passed** (Vitest/jsdom; not live UI evidence).
- `cd desktop && pnpm typecheck` — passed.
- `cd desktop && pnpm build` — passed; Vite transformed 124 modules.
- `python3 -m unittest discover -s scripts/e2e -p 'test_friend_lifecycle_driver.py' -v` — **6 passed**; the test module documents that it starts no apps or peers.
- `cargo test --offline --manifest-path desktop/src-tauri/Cargo.toml --lib --locked` — **44 passed, 0 failed**. Existing `noq_proto::TransportConfig::send_fairness` deprecation warning remains.
- The first locked Cargo attempt identified that `desktop/src-tauri/Cargo.lock` pinned the local `boru-core` package as `0.262.0` while the worktree is `0.263.0`. Offline resolution updated that one lock entry; the command above then passed with `--locked`. The lockfile update is retained for reproducible locked tests.
- `git diff --check` passed after the lock update. All live acceptance rows remain **NOT VERIFIED**; no live result artifact was produced.
