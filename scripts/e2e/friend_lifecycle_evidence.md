# Friend lifecycle live-fixture evidence

**Status: NOT ACCEPTED. No live application, peer, or friend lifecycle action was run.**

## Source and implemented harness

- Current task worktree source SHA verified for this run: `1504be0f489b76e1f2aab0fa30a197583c91f6f7` (`wt/brt-prep-03`).
- The current worktree includes the profile UI seam, friend runner scaffold, and evidence report; the inspected launcher and driver do not yet constitute a runnable live fixture.
- The required BRT-028 README, launcher, and driver were inspected. That fixture is room-specific and seeds a room catalog; it is not used or represented as relationship acceptance.
- Distinct friend-specific files: `friend_lifecycle_README.md`, `friend_lifecycle_driver.py`, `friend_lifecycle_two_peer.sh`, and `test_friend_lifecycle_driver.py`.
- The scaffold is deliberately gated. It currently has placeholder friend-MCP method names and aria-label selectors, only provisions one Tauri app plus an Iced/CLI peer, and does not start/bind the selected WebDriver port. It is therefore **not a runnable integrated E2E fixture** and must not be enabled by setting `BORU_FRIEND_E2E_ENABLED=1`.

## Executed evidence

- Current run: `python3 -m unittest scripts/e2e/test_friend_lifecycle_driver.py -v`: **3 passed** (fake-based driver contract tests only).
- Current run: `bash -n scripts/e2e/friend_lifecycle_two_peer.sh`, `python3 -m py_compile scripts/e2e/friend_lifecycle_driver.py scripts/e2e/test_friend_lifecycle_driver.py`, and `git diff --check`: passed.
- Current run from `desktop/`: `pnpm test`: **13 files / 45 tests passed**; `pnpm typecheck`: passed; `pnpm build`: passed, Vite transformed **124 modules**. Tests mock Tauri invoke and are component evidence, not live IPC.
- Current run: `cargo test --manifest-path desktop/src-tauri/Cargo.toml profile_alias_survives_runtime_reopen` exited 0 but selected **0 tests** (42 filtered across the current lib/main targets). It is **not** Rust reopen evidence. Cargo updated the generated workspace `Cargo.lock` during resolution; this generated mutation was reverted and is not part of the task diff.
- DEBSRV build/source provenance and live run: **NOT RUN in this continuation**. No confirmation of remote artifact/source SHA, and no live fixture execution.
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
