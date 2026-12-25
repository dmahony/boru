# Friend lifecycle live-fixture evidence

## Current task-worktree continuation (2026-12-25)

- The task worktree began this continuation at `8e5603a0ac705a7c6bddc66fd4ca99d72fc988f9` on `wt/brt-prep-03`. Task-owned edits are present locally; no push or native app/WebDriver live run occurred, and no user profile data was accessed.
- `cd desktop && pnpm test -- --run` — **PASS**, 13 files / 48 tests. `pnpm typecheck` and `pnpm build` — **PASS**; Vite transformed 124 modules.
- `cargo test --manifest-path desktop/src-tauri/Cargo.toml --lib friend` — **PASS**, 4 selected, 42 filtered.
- `python3 -m unittest discover -s scripts/e2e -p 'test_friend_lifecycle_driver.py' -v` — **PASS**, 6 tests; Python compilation and `friend_lifecycle_driver.py --help` — **PASS**.
- `git diff --check` — **PASS**. `pnpm lint` is **NOT RUN SUCCESSFULLY**: ESLint 9 reports there is no `eslint.config.(js|mjs|cjs)`; no lint configuration was added.
- The React/Tauri driver now has a bounded invitation/acceptance flow. It does not implement or verify decline, block/JavaScript-bypass rejection, direct-message delivery, or profile persistence after close/reopen. All four remain **NOT VERIFIED**; driver unit/source-contract tests are not live acceptance.
- A profile-edit regression was corrected: the React `update_alias` call now sends the Tauri command's `displayName` string rather than an `alias` field (and no longer sends null for an empty input). The component test asserts the command payload. The Tauri test command table now registers `list_friend_requests`; the production invoke handler already had that command.
- DEBSRV has Selenium 4.19.0, `tauri-driver`, `WebKitWebDriver`, and `xvfb-run`. `/home/dan/bin/rb` is absent on DEBSRV; the prescribed helper is local. No live run is claimed because exact remote `git rev-parse HEAD` and matching built-binary SHA-256 have not been read back for this task source. The provenance gate remains closed.

**Current status: PARTIAL.** The latest fresh-build Boru GUI/IPC run below passed reciprocal discovery and the decline/accept lifecycle with cleanup. The historical baseline sections below describe earlier source trees. React/Tauri live E2E, block/JavaScript-bypass, DM, profile-edit, and SQLite close/reopen behavior remain **NOT VERIFIED**; do not claim downstream acceptance for those rows.

The baseline and failed-run sections below are retained as historical evidence. The fresh-build run at the end supersedes them for the Boru GUI/IPC lifecycle only; it does not establish React/Tauri WebDriver or restart-persistence acceptance.

## Current integrated-worktree validation (2026-12-22)

- Worktree: `/mnt/500/boru-kanban-repo/.worktrees/t_daae1749`, branch `wt/brt-prep-03`; source HEAD before this evidence update: `b0374ab66fc86618c3f2c9e663fd5cfdbe37bfef` (verified with `git rev-parse HEAD`).
- `cd desktop && pnpm test -- --run` — **PASS**, 13 files / 47 tests.
- `cd desktop && pnpm typecheck` — **PASS**.
- `cd desktop && pnpm build` — **PASS**, 124 modules transformed.
- This validation reruns frontend/component checks only. It does not change the acceptance status of the outstanding React/Tauri live, SQLite reopen, block/bypass, DM, or profile persistence rows.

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

## Current task acceptance audit (2026-12-23)

- Exact local source HEAD: `4e69bc8a8593d7d5bbfde9c12fb432b8dbed6a68`, branch `wt/brt-prep-03`; worktree was clean before this evidence-only update. The integrated continuation is already in ancestry: signed-control implementation `147f29a19346da051e99e2f6d3e5800c716b8340`, outbound PairingService/Whisper handoff `33dce0c7c30c0b6e8c31f285ec178dc652228c94`, and validated Tauri acceptance UI `d1b7460f9db9913295da13fd968c5c8363cd2d99`. No source edits were duplicated.
- Local commands and results: `python3 -m unittest discover -s scripts/e2e -p 'test_friend_lifecycle_driver.py' -v` — **6 passed**; `python3 scripts/e2e/friend_lifecycle_driver.py --help` — **PASS**; `bash -n scripts/e2e/friend_lifecycle_two_peer.sh` — **PASS**; `git diff --check` — **PASS**. `cd desktop && pnpm test -- --run` — **13 files, 47 tests passed**; `pnpm typecheck` — **PASS**; `pnpm build` — **PASS**, 124 modules transformed. `cargo test --lib contact_control::tests -- --nocapture` — **5 passed**; `cargo test --lib pairing_service::tests::sqlite_accept -- --nocapture` — **3 passed**. These Rust tests are isolated unit/storage tests, not live UI or peer acceptance.

| Acceptance row | Outcome | Evidence / limitation |
|---|---|---|
| Real bounded disposable two-peer UI-to-Rust fixture | **PARTIAL** | Existing fresh-build Boru GUI-test IPC two-peer fixture passed as detailed above. It is not the requested React/Tauri WebDriver flow. |
| Continuation integrated exactly once | **VERIFIED** | Scoped source commits above are in ancestry; no duplicate source edits made. |
| Fresh random identities and owned cleanup | **VERIFIED for existing Boru fixture only** | Prior fixture result records two distinct fresh peers and cleanup. |
| WebDriver ownership/port 4444 and serialized use | **NOT VERIFIED / NOT RUN** | The existing friend runner is Boru GUI-test IPC, not Tauri/WebDriver; it does not own/bind WebDriver on 4444. No driver or app was started in this audit. |
| Request creation and accept/decline | **VERIFIED for existing Boru GUI/IPC fixture only** | Latest recorded fresh-build run observes reciprocal discovery, request/decline and request/accept outcomes on both peers. No React/Tauri claim. |
| Blocking and JavaScript-originated bypass rejection | **COMPONENT ONLY; live NOT RUN** | ContactsPanel unit test verifies its mock IPC/control behavior. No separate live peer/UI action was exercised for this row. |
| DM start/send/delivery | **NOT VERIFIED / NOT RUN** | Existing fixture does not send a DM; component test only covers delegating start to Rust. |
| React profile edit persistence and UI reopen | **COMPONENT/STORAGE ONLY; live NOT RUN** | Existing React profile editor and alias-reopen Rust test are not a real WebView-to-IPC close/reopen run. |
| DEBSRV source/build provenance and live React fixture | **NOT RUN** | No compliant React/Tauri two-peer fixture with supported separate-peer lifecycle controls, owned WebDriver, block/DM/reopen assertions, and artifact provenance was available to execute. Therefore no DEBSRV build or live launch was made; the existing Boru fixture is insufficient evidence for the requested rows. |
| Process-group cleanup | **VERIFIED for prior Boru fixture only** | Prior evidence reports `cleanup_complete=true`; no process was started in this audit. |

No claim of full task acceptance is made: the requested live React/Tauri WebDriver, blocking/JS-bypass, DM, profile-edit persistence/reopen and fresh DEBSRV provenance run remain unverified. The local checks above do not upgrade those rows.

## Refreshed verification (2026-12-23, current worktree)

- Source HEAD: `cb7d206429bc73f55eeb2315eb81656eb6bb3916` on `wt/brt-prep-03`; worktree clean before this report update. Predecessor evidence commit `b0374ab66fc86618c3f2c9e663fd5cfdbe37bfef` is an ancestor. Inspected scoped implementation commits `147f29a19346da051e99e2f6d3e5800c716b8340`, `33dce0c7c30c0b6e8c31f285ec178dc652228c94`, and `d1b7460f9db9913295da13fd968c5c8363cd2d99`; did not duplicate their source edits.
- `cd desktop && pnpm test -- --run` — **PASS**, 13 files / 47 tests. `pnpm typecheck` — **PASS**. `pnpm build` — **PASS**, 124 modules transformed.
- `python3 -m unittest discover -s scripts/e2e -p 'test_friend_lifecycle_driver.py' -v` — **PASS**, 6 tests. `bash -n scripts/e2e/friend_lifecycle_two_peer.sh`, `python3 -m py_compile scripts/e2e/friend_lifecycle_driver.py scripts/e2e/test_friend_lifecycle_driver.py`, and `git diff --check` — **PASS**.
- `cargo test --lib contact_control::tests -- --nocapture` — **PASS**, 5 tests. `cargo test --lib pairing_service::tests::sqlite_accept -- --nocapture` — **PASS**, 3 tests. These are isolated Rust tests, not live E2E.
- Earlier DEBSRV preflight in this sequence: local `/home/dan/bin/rb` exists, but `ssh debsrv 'ls -l /home/dan/bin/rb'` failed with `No such file or directory`; no remote build was attempted at that time. No app, WebDriver, port, profile, or database was started/touched in that run.
- All acceptance outcomes remain as listed above; in particular the Boru GUI/IPC request/decline/accept run is not React/Tauri WebDriver evidence.

## Build-only follow-up (2026-12-23)

- Worktree: `/mnt/500/boru-kanban-repo/.worktrees/t_daae1749`, branch `wt/brt-prep-03`, HEAD `ab8209834c02e46c27bccba1cd89bad375ce0bbc`. The only task-worktree delta is `desktop/src-tauri/Cargo.lock`, aligning its path package `boru-core` from `0.262.0` to the root manifest's `0.263.0`. The final lockfile diff is one version-line change; no dependency versions changed. `cargo metadata --offline --locked --format-version 1 --no-deps --manifest-path desktop/src-tauri/Cargo.toml` and `git diff --check` pass.
- Local SHA-256: `desktop/src-tauri/Cargo.toml` = `64c4f353cabb2be7ebb2188f951db85083a2b975d35f7309cbe0786bd72d362a`; `desktop/src-tauri/Cargo.lock` = `ca0515c7306fbf8300c37157418358605f096d5f60d2d2dc0169af7753e660e6`.
- Remote compile check: `/home/dan/bin/rb check --locked --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop`, run from this task worktree — **PASS**, exit 0 in 43.12 seconds. Cargo reported the remote source path `/media/4TBA/boru-build/work-1`, checked `boru-core v0.263.0` and `boru-desktop`, and finished the dev profile. One pre-existing deprecation warning came from patched `iroh/src/endpoint/quic.rs:262` (`TransportConfig::send_fairness`).
- The wrapper synchronized the current worktree snapshot before Cargo ran. No remote Git HEAD or artifact hash was read back, so an independently verified remote source SHA/artifact identity is still **NOT VERIFIED**. This is compile evidence only, not React/Tauri live acceptance.
- No app, WebDriver, peer, port, profile, or database was launched or accessed. The existing live React/Tauri, block/JavaScript-bypass, DM, and profile close/reopen criteria remain unverified; no acceptance row above is upgraded by this build check.

## Final local verification and disposition (2026-12-23)

- Source HEAD: `ab8209834c02e46c27bccba1cd89bad375ce0bbc` on `wt/brt-prep-03` before this report update. Pending task-owned changes are limited to the documented one-line `desktop/src-tauri/Cargo.lock` path-package version alignment and this evidence report.
- `cd desktop && pnpm test -- --run` — **PASS**, 13 files / 47 tests; `pnpm typecheck` — **PASS**; `pnpm build` — **PASS**, 124 modules transformed.
- `python3 -m unittest discover -s scripts/e2e -p 'test_friend_lifecycle_driver.py' -v` — **PASS**, 6 tests; `bash -n scripts/e2e/friend_lifecycle_two_peer.sh`, `python3 -m py_compile scripts/e2e/friend_lifecycle_driver.py scripts/e2e/test_friend_lifecycle_driver.py`, and `git diff --check` — **PASS**.
- `cargo test --lib contact_control::tests -- --nocapture` — **PASS**, 5 tests; `cargo test --lib pairing_service::tests::sqlite_accept -- --nocapture` — **PASS**, 3 tests. The first cold compile attempt timed out after 600 seconds; retry completed successfully. These are isolated Rust tests, not live UI/peer E2E.
- `cargo metadata --offline --locked --format-version 1 --no-deps --manifest-path desktop/src-tauri/Cargo.toml` — **PASS**. The earlier `/home/dan/bin/rb check --locked --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop` passed (43.12s), but no independent remote source SHA or binary hash was read back.
- Acceptance rows remain: real two-peer React/Tauri WebDriver fixture **NOT VERIFIED**; request/accept/decline **verified only in the separate Boru GUI/IPC run documented above**, not React; live block/JavaScript-bypass rejection **NOT VERIFIED**; live DM start/send/delivery **NOT VERIFIED**; live profile edit plus close/reopen persistence **NOT VERIFIED**; exact DEBSRV source/build provenance **NOT VERIFIED**. Component, unit, and isolated-store evidence is not substituted for these live criteria.
- No fresh live run was attempted: the currently executable friend runner starts two Boru GUI-test MCP peers, not Tauri/WebDriver sessions; it does not own port 4444 and has no React control path. The Iced peer MCP provides room actions only, and the existing React friend-request action depends on a discovered-peer projection rather than a supported separate-peer friend control. Launching the current scaffold cannot safely establish the requested rows. No app, driver, peer, port, profile, or database was touched in this final verification.

## Recovery verification (2026-12-24, current task worktree)

- Worktree source SHA: `ca6d8ca824c40e932fd987789cc9f1a6616c22b8` on `wt/brt-prep-03`; clean before this entry. Prerequisite commits `147f29a19346da051e99e2f6d3e5800c716b8340`, `33dce0c7c30c0b6e8c31f285ec178dc652228c94`, and `d1b7460f9db9913295da13fd968c5c8363cd2d99` were confirmed in ancestry; their exact scoped diffs were inspected. Required BRT-028 README, launcher, and driver were read first.
- Frontend: `cd desktop && pnpm test -- --run` — **PASS**, 13 files / 47 tests; `pnpm typecheck` — **PASS**; `pnpm build` — **PASS**, 124 modules.
- Fixture contracts: `python3 -m unittest discover -s scripts/e2e -p 'test_friend_lifecycle_driver.py' -v` — **PASS**, 6 tests; `bash -n scripts/e2e/friend_lifecycle_two_peer.sh`, `python3 -m py_compile scripts/e2e/friend_lifecycle_driver.py scripts/e2e/test_friend_lifecycle_driver.py`, and `git diff --check` — **PASS**.
- DEBSRV: `/home/dan/bin/rb check --locked --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop` — **PASS**, exit 0; Cargo checked `boru-core v0.263.0` and `boru-desktop`, with one existing iroh deprecation warning. `/home/dan/bin/rb test --lib contact_control::tests -- --nocapture` — **5 passed**; `/home/dan/bin/rb test --lib pairing_service::tests::sqlite_accept -- --nocapture` — **3 passed** (two existing unused-mut warnings). Remote `desktop/src-tauri/Cargo.lock` SHA-256 `ca0515c7306fbf8300c37157418358605f096d5f60d2d2dc0169af7753e660e6` matches local. The remote worktree's git metadata points to unavailable `/mnt/500/boru-kanban-repo/.git/worktrees/t_daae1749`, so remote `git rev-parse HEAD` failed; full remote Git source-SHA identity is therefore **NOT VERIFIED**. This was a check/test run, not a live build or app launch.
- `ssh debsrv` confirmed `tauri-driver`, `WebKitWebDriver`, `xvfb-run`, and `pnpm` are installed; `/home/dan/bin/rb` is **local-only**, as expected. No WebDriver or app was launched and port 4444 was not probed or bound.

| Original acceptance row | Current result | Basis |
|---|---|---|
| Two real isolated peers, fresh identities, owned cleanup | **NOT VERIFIED in React/Tauri** | Historical Boru GUI/IPC peer fixture passed, but it is not two controlled React/Tauri sessions. |
| UI-created friend request; accept and decline; peer-visible signed transitions | **PARTIAL** | Historical GUI/IPC request/accept/decline passed; current real React/WebDriver path not implemented or run. |
| Block and JavaScript-originated bypass rejection | **NOT VERIFIED live** | ContactsPanel mocked component test exists; no live separate peer/UI test. |
| DM start/send/delivery | **NOT VERIFIED live** | No real React/Tauri peer DM execution. |
| React profile edit, persistence and close/reopen | **NOT VERIFIED live** | Component test and isolated alias persistence test are not real WebView/IPC restart evidence. |
| DEBSRV source/build provenance and live fixture | **NOT VERIFIED** | Remote check/tests passed, but remote Git source SHA readback failed and no live run was made. |
| No established user profile/database or unrelated process touched | **VERIFIED for this run** | No live app/driver/peer was started; no port 4444 operation was attempted. |
| Identity/security policy preserved | **VERIFIED for this run** | No source implementation changes were made; acceptance remains partial. |


## Current implementation checkpoint (2026-12-24)

- Starting checkout was `5ff389afa05741720ccc675371a75a9ca9755b4e` on `wt/brt-prep-03`, not `ca6d8ca`; existing commits were preserved and no reset/rebase/push was performed. Required BRT-028 README, launcher and driver were read. Prerequisite scoped commit details inspected: `147f29a19346da051e99e2f6d3e5800c716b8340` (signed contact controls), `33dce0c7c30c0b6e8c31f285ec178dc652228c94` (PairingService/Whisper outbound), `d1b7460f9db9913295da13fd968c5c8363cd2d99` (validated invitation React UI), and `b0374ab66fc86618c3f2c9e663fd5cfdbe37bfef` (evidence).
- Implemented a minimal `create_peer_invitation` Tauri command and a real React “Create invitation” control in My profile. The command derives the peer public key and alias from the running runtime, includes no caller-supplied identity/address hints, and returns a standard `PeerInvitation` URI. Added a component test for the UI wiring. This is a prerequisite UI-to-IPC slice only: no two-Tauri WebDriver runner was implemented in this checkpoint.
- `cd desktop && pnpm test -- --run` — **PASS**, 13 files / 48 tests; `pnpm typecheck` — **PASS**; `pnpm build` — **PASS**, 124 modules transformed.
- `cargo check --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop` — **PASS**, 1m55s (existing iroh deprecation warning). The attempted focused `cargo test ... create_peer_invitation` exited 0 but selected **0 tests**; it is not counted as behavioral test evidence.
- `python3 -m unittest discover -s scripts/e2e -p 'test_friend_lifecycle_driver.py' -v` — **PASS**, 6 tests; shell syntax, Python compilation and `git diff --check` — **PASS**. These are scaffold/source checks, not live UI coverage.
- Frontend dependency note: the worktree's `desktop/node_modules` is a symlink to `/home/dan/iroh-gossip-chat/desktop/node_modules`. The first frontend test failed because the linked vitest module was missing. `CI=true pnpm install --frozen-lockfile` then populated/recreated that linked dependency directory (lockfile unchanged); this was an unintended write outside the task worktree. No tracked canonical-checkout file was changed, but the shared node_modules directory was touched. Subsequent frontend commands above passed.

| Original acceptance criterion | Result at this checkpoint | Evidence / reason |
|---|---|---|
| Bounded fixture runs two separate Tauri apps with independent WebDriver sessions and real React controls | **NOT VERIFIED / NOT RUN** | The existing friend fixture still launches two Boru GUI-test peers; no two-Tauri/WebDriver orchestration was added or launched. |
| Fresh random identities, isolated directories, process-group cleanup | **NOT VERIFIED for Tauri fixture** | New command and component test did not create an app/profile. Historical GUI fixture evidence is not equivalent. |
| Driver/port 4444 ownership, serialization, fail-closed conflict behavior | **NOT VERIFIED / NOT RUN** | Port 4444 was not probed, bound, or used. |
| Friend request creation, accept and decline through actual UI and peer delivery | **NOT VERIFIED live** | Existing component and historical GUI/IPC results are not live React/Tauri evidence. |
| Block and JavaScript-originated bypass rejection | **NOT VERIFIED live** | Existing mocked component coverage only; no two-app state observation. |
| DM start, send and peer delivery | **NOT VERIFIED live** | No Tauri app or DM was started. |
| Profile edit persistence through close/reopen | **NOT VERIFIED live** | Existing profile component and isolated Rust storage evidence only. |
| Live run only after DEBSRV source/build provenance readback matches | **NOT RUN** | The required WebDriver fixture was not ready; no live launch was attempted. `/home/dan/bin/rb` provenance workflow was not invoked in this checkpoint. |
| Preserve friend/identity policy and read-only post-action observation | **PARTIAL** | New invitation command uses the active runtime identity and standard invitation builder; the full fixture's action/readback path is absent. |

No live acceptance is claimed. The source/build provenance SHA, live artifacts, all Tauri/WebDriver behavior, and requested local commit are still outstanding.

### Post-checkpoint provenance and commit

- Local implementation commit: `5897646c2bb9f74b505a265e8d0fc6996abc808b` on `wt/brt-prep-03`; source SHA verified locally with `git rev-parse HEAD`. Worktree was clean after commit.
- `/home/dan/bin/rb check --locked --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop` ran from this exact worktree — **PASS**, exit 0, 7.06s; remote Cargo checked `boru-core v0.263.0` and `boru-desktop`, with one existing `send_fairness` deprecation warning.
- Remote source readback: `ssh debsrv "git -C /media/4TBA/boru-build/work-1 rev-parse HEAD"` — **FAIL**, exit 128, `fatal: not a git repository: /mnt/500/boru-kanban-repo/.git/worktrees/t_daae1749`. Direct SHA-256 readback did match the local changed files: `desktop/src-tauri/src/lib.rs` `935d8a93c91c860c4812e3cde2fda5ba1a07ef4b59755a8b270f14fc0daf3797`; `desktop/src/ContactsPanel.tsx` `5905fde8037a1d07b35fad72329e81a29de9430bbd503cf5dd4ce3d6ad7fdb27`; `desktop/src/ContactsPanel.test.tsx` `78f2bad117d93cbb555f45e09122ba43e0ee6bbd8bad282554c9aace7b62a45a`; evidence `ded9048aed744ad2880f0ea3748e645ae66903e0093a2789152c0076fd13be32`. File hashes are not a substitute for the required remote Git source-SHA readback; live launch stayed gated and was **NOT RUN**.



## Recovery verification (2026-12-24, run 11122)

- Worktree: `wt/brt-prep-03`, source SHA `2d3b10c1ecfc55563c782d0930d148fb9a43c340`; clean before this evidence update. Required BRT-028 README, launcher, and WebDriver driver were read. Prerequisite signed-control/outbound/acceptance commits remain integrated.
- Current source inspection corrects an older stale limitation: `src/desktop_runtime.rs:955-1005` already consumes `WhisperEvent::Control`, invokes `contact_control::apply_received_control` with the runtime local key and transport sender, and emits `FriendsListChanged` after Applied/Duplicate. This is source/unit evidence, not a React/Tauri live run. No duplicate receiver was added.
- `python3 -m unittest discover -s scripts/e2e -p 'test_friend_lifecycle_driver.py' -v` — **PASS**, 6 tests; `bash -n scripts/e2e/friend_lifecycle_two_peer.sh`, Python compilation of both fixture Python files, and `git diff --check` — **PASS**.
- `cd desktop && pnpm test -- --run` — **PASS**, 13 files / 47 tests; `pnpm typecheck` — **PASS**; `pnpm build` — **PASS**, 124 modules transformed.
- `cargo test --lib contact_control::tests -- --nocapture` — **PASS**, 5 tests; `cargo test --lib pairing_service::tests::sqlite_accept -- --nocapture` — **PASS**, 3 tests. These are isolated Rust/storage tests only.
- `/home/dan/bin/rb check --locked --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop` — **PASS**, exit 0, 8.48s. Wrapper output compiled `boru-core v0.263.0` and `boru-desktop` from `/media/4TBA/boru-build/work-1`; existing iroh deprecation warning only. This is a build check, not a standalone source-Git-SHA readback or live run.

## Current continuation update (2026-12-25, decline control delivery)

- Preserved the pre-existing dirty worktree; branch remains `wt/brt-prep-03` at committed HEAD `8e5603a0ac705a7c6bddc66fd4ca99d72fc988f9`. No reset, broad staging, push, app launch, profile access, or port operation occurred.
- Implemented signed rejection delivery for the existing Tauri `decline_friend_request` command: it validates the persisted incoming request and blocked-peer state, persists the decline, signs `ContactAction::FriendRequestRejected` with the active runtime identity, and sends through the existing Whisper handle. React now distinguishes sent vs local-only accept/decline outcomes. This is implementation/component/unit evidence only; no live second-peer observation is claimed.
- `cargo test --manifest-path desktop/src-tauri/Cargo.toml --lib friend` — **PASS**, 4 tests. The specifically named lifecycle test also passed (1 selected). A first `--exact` invocation selected 0 tests; it is not counted as evidence.
- `cd desktop && pnpm test -- --run` — **PASS**, 13 files / 48 tests; `pnpm typecheck` — **PASS**; `pnpm build` — **PASS**, 124 modules transformed. `git diff --check` — **PASS**; Python compilation/help and driver unit suite — **PASS**, 6 tests.
- The current React/Tauri driver remains invitation/acceptance-only and is not a complete executable acceptance fixture. Blocking/JS bypass, DM delivery, profile close/reopen and full lifecycle remain **NOT VERIFIED live**. No `/home/dan/bin/rb` provenance run or live run was performed in this continuation; required remote source/binary provenance is still not demonstrated. No commit was made because the original full fixture acceptance has not been achieved.

## Refreshed local verification and provenance (2026-12-25)

- Worktree: `/mnt/500/boru-kanban-repo/.worktrees/t_daae1749`, branch `wt/brt-prep-03`; source HEAD `0c81d1125d77b46821246dce2e53271c62dd4e15` before this evidence append.
- Re-read `scripts/e2e/README.md`, `scripts/e2e/brt028_two_peer.sh`, and `scripts/e2e/brt028_driver.py`. Inspected prerequisite commits `147f29a19346da051e99e2f6d3e5800c716b8340`, `33dce0c7c30c0b6e8c31f285ec178dc652228c94`, `d1b7460f9db9913295da13fd968c5c8363cd2d99`, and evidence commit `b0374ab66fc86618c3f2c9e663fd5cfdbe37bfef`; no duplicate implementation was made. React controls/IPC inspected in `ContactsPanel.tsx`: `accept_invitation`, `create_peer_invitation`, `friend_request`, `accept_friend_request`, `decline_friend_request`, `block_friend`, `start_direct_message`, `update_alias`, and `send_message`.
- `cd desktop && pnpm test -- --run` — **PASS**, 13 files / 48 tests; `pnpm typecheck` — **PASS**; `pnpm build` — **PASS**, 124 modules transformed.
- `python3 -m unittest discover -s scripts/e2e -p 'test_friend_lifecycle_driver.py' -v` — **PASS**, 6 tests; `bash -n scripts/e2e/friend_lifecycle_two_peer.sh`, Python compile of both fixture Python files, and `git diff --check` — **PASS**.
- `cargo test --lib contact_control::tests -- --nocapture` — **PASS**, 5 tests; `cargo test --lib pairing_service::tests::sqlite_accept -- --nocapture` — **PASS**, 3 tests. Existing `unused_mut` warnings only.
- `/home/dan/bin/rb check --locked --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop` — **PASS**, exit 0 in 43.38s. `/home/dan/bin/rb build --locked --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop` — **PASS**, exit 0 in 2m54s; existing `send_fairness` deprecation warning.
- Remote source file SHA-256 values match this worktree: `desktop/src-tauri/src/lib.rs` `935d8a93c91c860c4812e3cde2fda5ba1a07ef4b59755a8b270f14fc0daf3797`; `desktop/src/ContactsPanel.tsx` `5905fde8037a1d07b35fad72329e81a29de9430bbd503cf5dd4ce3d6ad7fdb27`; `desktop/src/main.tsx` `132c89a547a70c9c0c292f396685792bbe50bfe0ae1d3969db19b0ab3df13b4f`; `scripts/e2e/friend_lifecycle_driver.py` `4d331d09f9ec3e831b5aa5eaab49c4892b4571b2b1c042895a25b6cb2ec16178`; `scripts/e2e/friend_lifecycle_two_peer.sh` `80bb0b9b7d15d82a1c8c903e023916efdfbbb29717fee6a0ae9ce018bc220f28`; `src/desktop_runtime.rs` `e5f72234ee600d7823473b606901ceeba2e21f8af54a9b5172fc28125074dfbd`; `src/contact_control.rs` `ee9d25f3bdb67d2b6578ca06cfc394dcef64b0f1b8797e2280d3579f25365abf`; `desktop/src-tauri/Cargo.lock` `ca0515c7306fbf8300c37157418358605f096d5f60d2d2dc0169af7753e660e6`.
- Remote `git rev-parse HEAD` still fails because the synchronized `.git` pointer references unavailable `/mnt/500/boru-kanban-repo/.git/worktrees/t_daae1749`. Remote binary `/media/4TBA/boru-build/work-target-1/debug/boru-desktop` exists, SHA-256 `fd156b47c702e7e520c3c8c6d729bfb1a94eed3ad1241f327a1a700e0c4a373c`; the build command's output did not identify its artifact path, and no matching local binary hash was obtained. Thus source-file hashes are matched, but direct binary-to-source binding is **NOT VERIFIED**.
- **Acceptance unchanged:** no real two-Tauri React/WebDriver fixture was delivered or launched; port 4444 was not inspected or touched. Live React request/accept/decline, block/JavaScript-bypass, DM delivery, profile persistence/reopen, and owned Tauri process cleanup remain **NOT VERIFIED**. Historical Boru GUI/IPC request/accept/decline evidence remains limited to that separate fixture. No established profile/database or unrelated process was touched. No implementation commit or push was made.
