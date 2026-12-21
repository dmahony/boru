# Friend lifecycle live-fixture evidence

**Status: NOT ACCEPTED. No live application, peer, or friend lifecycle action was run.** The current continuation re-inspected the parent acceptance matrix and source seams at `c437098fc2d274a7d9133141dcd57aed2d8932cd`; it made no source changes and ran no live fixture. The existing scaffold remains unsafe to execute as E2E.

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
