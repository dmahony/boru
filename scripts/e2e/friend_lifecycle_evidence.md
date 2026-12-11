# Friend lifecycle live-fixture evidence

**Status: NOT ACCEPTED. No live application, peer, or friend lifecycle action was run.**

## Source and implemented harness

- Current task worktree source SHA: `2ce17157bd4d6a2fce9d9da335dca2b5d087c423` (`wt/brt-prep-03`).
- It contains the profile UI seam (`ad9d1357f`), harness scaffold (`704925fe8`), and initial evidence (`2ce17157b`).
- The required BRT-028 README, launcher, and driver were inspected. That fixture is room-specific and seeds a room catalog; it is not used or represented as relationship acceptance.
- Distinct friend-specific files: `friend_lifecycle_README.md`, `friend_lifecycle_driver.py`, `friend_lifecycle_two_peer.sh`, and `test_friend_lifecycle_driver.py`.
- The scaffold is deliberately gated. It currently has placeholder friend-MCP method names and aria-label selectors, only provisions one Tauri app plus an Iced/CLI peer, and does not start/bind the selected WebDriver port. It is therefore **not a runnable integrated E2E fixture** and must not be enabled by setting `BORU_FRIEND_E2E_ENABLED=1`.

## Executed evidence

- `python3 -m unittest scripts/e2e/test_friend_lifecycle_driver.py -v`: 3 tests passed. These test fail-closed control checking and bypass-result validation with fakes; they are driver unit tests, not live app evidence.
- `bash -n scripts/e2e/friend_lifecycle_two_peer.sh`: passed (syntax only).
- `python3 -m py_compile scripts/e2e/friend_lifecycle_driver.py scripts/e2e/test_friend_lifecycle_driver.py`: passed (syntax only).
- `cd desktop && pnpm test`: 13 files / 45 tests passed (component tests; invoke is mocked).
- `cd desktop && pnpm typecheck`: passed.
- `cd desktop && pnpm build`: passed; Vite transformed 124 modules.
- `cargo test --manifest-path desktop/src-tauri/Cargo.toml friend_lifecycle_commands_enforce_blocking_and_typed_errors`: 1 passed, 41 filtered. This is isolated IPC/store harness evidence (the test seeds its own harness data), not live peer/UI evidence. The generated Cargo.lock version-only mutation was reverted.
- `git diff --check`: passed before evidence-report update.
- DEBSRV: `/home/dan/bin/rb build --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop` was attempted from source SHA `2ce17157bd4d6a2fce9d9da335dca2b5d087c423`; it exited `255` after printing only `Updating crates.io index`. No remote artifact/source SHA was established; therefore no live run was attempted.
- No Boru processes or ports were started/attached to; no profile/database or relationship state was touched. Consequently no cleanup claim is made for a live run.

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
