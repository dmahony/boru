# Friend lifecycle live-fixture evidence

**Status: NOT ACCEPTED.** The current continuation re-inspected the parent acceptance matrix and source seams at `c437098fc2d274a7d9133141dcd57aed2d8932cd`; no source changes were made in that inspection. The latest actual fixture run launched two distinct fresh peers but failed during initial discovery: peer A did not discover peer B. No friend request, decline, accept, signed-control exchange, or recipient SQLite reopen was reached; those behaviors remain **NOT VERIFIED**.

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
- This repeat confirms the prior discovery failure; friend lifecycle and persistence remain **NOT VERIFIED**.
