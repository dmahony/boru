# Friend lifecycle live-fixture evidence

**Status: NOT ACCEPTED. No live application, peer, or friend lifecycle action was run.**

## Source and implemented harness

- Worktree source before harness integration: `ad9d1357fe4e4a9e54ca839da7288173bb6dbdd4`.
- Harness scaffold integrated as commit `704925fe8` (cherry-pick of `c4ecc4cfc403df72ca6990c56739edf5b087de6c`).
- The required BRT-028 README, launcher, and driver were inspected. That fixture is room-specific and seeds a room catalog; it is not used or represented as relationship acceptance.
- Distinct friend-specific files: `friend_lifecycle_README.md`, `friend_lifecycle_driver.py`, `friend_lifecycle_two_peer.sh`, and `test_friend_lifecycle_driver.py`.
- The scaffold is deliberately gated. It currently has placeholder friend-MCP method names and aria-label selectors, only provisions one Tauri app plus an Iced/CLI peer, and does not start/bind the selected WebDriver port. It is therefore **not a runnable integrated E2E fixture** and must not be enabled by setting `BORU_FRIEND_E2E_ENABLED=1`.

## Executed evidence

- `python3 -m unittest scripts/e2e/test_friend_lifecycle_driver.py -v`: 3 tests passed. These test fail-closed control checking and bypass-result validation with fakes; they are driver unit tests, not live app evidence.
- `bash -n scripts/e2e/friend_lifecycle_two_peer.sh`: passed (syntax only).
- `python3 -m py_compile scripts/e2e/friend_lifecycle_driver.py`: passed (syntax only).
- `git diff --check`: passed.
- No `rb` build or DEBSRV run was performed in this attempt. No remote source SHA was verified.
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
