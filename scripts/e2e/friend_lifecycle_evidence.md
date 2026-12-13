# Friend lifecycle live-fixture evidence

**Status: NOT ACCEPTED. No live application, peer, or friend lifecycle action was run.**

## Source and implemented harness

- Current task worktree source SHA for this run: `0b34019b6c10b452c2aa0e9c5ca0861878560c6c` (`wt/brt-prep-03`; worktree had no pre-run source modifications).
- The current worktree includes the profile UI seam, friend runner scaffold, and evidence report; the inspected launcher and driver do not yet constitute a runnable live fixture.
- The required BRT-028 README, launcher, and driver were inspected. That fixture is room-specific and seeds a room catalog; it is not used or represented as relationship acceptance.
- Distinct friend-specific files: `friend_lifecycle_README.md`, `friend_lifecycle_driver.py`, `friend_lifecycle_two_peer.sh`, and `test_friend_lifecycle_driver.py`.
- The scaffold is deliberately gated. It currently has placeholder friend-MCP method names and aria-label selectors, only provisions one Tauri app plus an Iced/CLI peer, and does not start/bind the selected WebDriver port. It is therefore **not a runnable integrated E2E fixture** and must not be enabled by setting `BORU_FRIEND_E2E_ENABLED=1`.

## Executed evidence

- Current run: `python3 -m unittest scripts/e2e/test_friend_lifecycle_driver.py -v`: **3 passed** (fake-based driver contract tests only).
- Current run: `bash -n scripts/e2e/friend_lifecycle_two_peer.sh`, `python3 -m py_compile scripts/e2e/friend_lifecycle_driver.py scripts/e2e/test_friend_lifecycle_driver.py`, and `git diff --check`: passed.
- Current run from `desktop/`: `pnpm test`: **13 files / 45 tests passed**; `pnpm typecheck`: passed; `pnpm build`: passed, Vite transformed **124 modules**. Tests mock Tauri invoke and are component evidence, not live IPC.
- Current run: `/home/dan/bin/rb build --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop` exited **255**. Output reached `Compiling boru-core v0.263.0` and `Compiling boru-desktop`; the remote build did not complete, and remote source/artifact SHA could not be verified. `ssh debsrv '/home/dan/bin/rb --help'` also returned `/home/dan/bin/rb: No such file or directory` (the executable is available in this worker environment, not at that path on the SSH target).
- Current run: `cargo test --manifest-path desktop/src-tauri/Cargo.toml profile_alias_survives_runtime_reopen -- --exact --nocapture` exited 0 but selected **0 tests** (42 filtered across the current lib/main targets). It is **not** Rust reopen evidence. Cargo updated the generated `desktop/src-tauri/Cargo.lock` during resolution; this generated mutation was reverted.
- No DEBSRV live test command was run: the required binaries were not produced by the failed remote build, and source provenance was not established. No fixture was started.
- No Boru processes or ports were started/attached to; no established profile/database or relationship state was touched. Therefore no live cleanup claim is made.

## Acceptance rows

| Requirement | Result | Evidence / limitation |
|---|---|---|
| Two real isolated peers with unique roots and cleanup | NOT RUN | Current launcher provisions one desktop and one Iced peer, but does not implement two independently controlled React/Tauri instances; the harness is gated and incomplete. |
| Request creation and accept/decline through real UI/IPC | NOT RUN | Current UI component exposes these controls, but runner selectors and separate-peer friend control methods are placeholders; no action occurred. |
| Blocking and JS-originated bypass rejection against live state | NOT RUN | Only fake-based driver unit validation exists; no live dispatch occurred. |
| DM start/send/delivery across peers | NOT RUN | No peer transport or actual messages were exercised. |
| Profile edit persistence through React/Tauri and reopen | NOT RUN | Component and isolated Rust evidence are separate; no live UI save/reopen was performed in this run. |
| Reproducible DEBSRV execution with exact source SHA and nonzero live assertions | NOT RUN | No live command executed; source SHA/artifacts unavailable. |
| No established profiles/databases touched | VERIFIED | No application was started and no profile/database was accessed. |

Passing driver unit tests or prior component/isolated-state tests do not satisfy any NOT RUN live row. No identity/security policy changes were made.
