# React/Tauri friend lifecycle E2E evidence

**Historical status superseded.** The latest exact-source DEBSRV acceptance run is recorded below; the earlier partial evidence remains retained for provenance. Component and isolated Rust IPC/state evidence in the sections below do not by themselves satisfy the live acceptance row.

## Final exact-source DEBSRV acceptance (2026-12-29)

A fresh isolated two-peer Tauri/WebDriver run passed all **23/23 steps**, including remote DM receipt, blocked-peer JavaScript bypass rejection, restart persistence, and owned-process cleanup. The candidate was built with `pnpm exec tauri build --debug --no-bundle` from source `e098595cfcea2f3a7d49ed9f557d2e937b88b637` (tree `89a841198f419e2a600a5e2752c96e873c02268e`); binary SHA-256: `ec90cbf49d57502a902460feef853b3fc7ac2151b44c9d218b0d4fa0005aa08b`.

- Live result: `/media/4TBA/boru-build/t_278d6a5d/artifacts/friend-react-e2e-acceptance-20261229-run1/friend-react-e2e-d20b3a1c2b264c44a42a580e55c95546/result.json`
- Focused accepted-friend persistence/subscription regression: 1/1 passed; direct-message test filter: 4/4 passed; runner unittest: 17/17 passed.
- Owned process groups were dead, owned PIDs reaped, and all owned ports free. Protected port 1420 remained on pre-existing Python PID 132055 and was not modified.
- This evidence is for the React/Tauri lifecycle. Separate native-Iced two-peer parity was not exercised; the Iced friend tests/build are reported in the task handoff, not inferred from this E2E.

## Latest verification (2026-12-11)

Source base: `5ccbb45787406318e8046266e2734e024ff1276a`; working changes are the React own-profile display-name editor/test plus this report and `desktop/scripts/friend-lifecycle-checks.sh`. The new React test is still a mocked `invoke` component test.

Executed successfully:

- `desktop/scripts/friend-lifecycle-checks.sh` — 13 Vitest files / 45 tests passed; targeted Rust command test 1 passed (`tests::friend_lifecycle_commands_enforce_blocking_and_typed_errors`).
- `cd desktop && pnpm typecheck` — passed.
- `cd desktop && pnpm build` — passed; Vite emitted `index-B_0waLhv.js` (424.52 kB) and `index-C4hEB76p.css` (14.08 kB).
- `/home/dan/bin/rb build --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop` — passed on DEBSRV.
- `/home/dan/bin/rb build --features gui --bin boru` — passed on DEBSRV.
- `git diff --check` — passed.

No live fixture was run. The builds only establish that the binaries build from this worktree sync; they do not exercise live behavior. The existing BRT-028 scripts were inspected: they contain a real disposable launcher, but their driver is specifically room-message flow and seeds the room catalog. Its Iced MCP surface has no friend lifecycle commands. No relationship state was seeded and no WebDriver/MCP/UI app was started. Thus every live row below remains NOT RUN/PARTIAL; no live acceptance is claimed.

`ContactsPanel` now has a display-name edit form that uses the existing authorized `update_alias` Tauri command (identity/security behavior unchanged); a component test asserts the IPC call and UI success state.

Executable DEBSRV/worktree check command: `desktop/scripts/friend-lifecycle-checks.sh` (run from any working directory). It runs the frontend Vitest suite and the Rust friend-lifecycle IPC/state regression. It explicitly does not call itself a live E2E suite. The Rust `Harness` uses hermetic test runtime state; it is not two separate peer app processes or actual WebView/UI automation.

## Executed test evidence

- `desktop/scripts/friend-lifecycle-checks.sh`: **13 Vitest files / 45 tests passed**, followed by **1 Rust test passed** (`tests::friend_lifecycle_commands_enforce_blocking_and_typed_errors`).
- `pnpm typecheck`: passed.
- ContactsPanel tests mock Tauri `invoke`; they do not verify real frontend-to-Rust dispatch.
- The Rust test verifies isolated command behavior/state and blocked-peer rejection, but does not create two live peers, transport friend requests, or deliver a DM over the network.
- No established profile or database was opened or modified. The Rust test fixture uses a temporary profile root.

## Required live coverage — unsupported / not verified

| Acceptance row | Result | Reason/evidence |
|---|---|---|
| Two isolated live peers with unique disposable identity/data roots and guaranteed process cleanup | NOT RUN | The repository has a reusable BRT-028 Tauri/WebDriver + Iced-peer runner (`scripts/e2e/brt028_two_peer.sh`, `brt028_driver.py`), but it is room-specific. It seeds a room row and its peer MCP actions cover room traffic, not friend lifecycle. It cannot be relabeled as this acceptance fixture. |
| UI-to-Rust friend request, accept and decline across peers | NOT RUN | UI tests mock `invoke`; Rust test seeds isolated store state rather than receiving requests from a second peer. |
| Blocking and JavaScript-originated bypass rejection against live Rust state | NOT RUN | Rust regression verifies blocked request rejection, but JS is not connected to a live app process. |
| DM start and message delivery between peers | NOT RUN | No two-peer transport / live UI send-and-receive performed. |
| Restart persistence through the live UI/IPC | NOT RUN | Existing isolated storage regression evidence is not a live app restart. |
| Profile edit and persistence through React | PARTIAL | React form and mocked invoke component test now exist; Rust `update_alias` persistence is an existing command path, but live UI→IPC save and process restart was not run. |
| Executable DEBSRV command | PARTIAL | `desktop/scripts/friend-lifecycle-checks.sh` runs component and Rust regression tests, but is deliberately not a live E2E command. |

Do not interpret passing component or Rust state tests as acceptance of the live two-peer criteria. The exact live rows above remain unverified; no acceptance claim is made.
