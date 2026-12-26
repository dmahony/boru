# Friend lifecycle integration evidence

Run date: 2026-12-26. Worktree branch: `wt/t_7a94a691`. Source commit before this verification pass: `a3e8d0892ed0e6b3ee869fcaa602de85c7f37e9d` (HEAD matched `origin/wt/t_7a94a691`).

## Evidence rows

| Layer | Command / observation | Result | Counts and limitation |
|---|---|---|---|
| Runner component tests | `python3 -m unittest scripts/e2e/test_friend_lifecycle_driver.py -v` | PASS | 3 tests: required-controls success, required-controls fail-closed, bypass rejection assertion. Helper/component logic only. |
| Shell syntax | `bash -n scripts/e2e/friend_lifecycle_two_peer.sh` | PASS | Syntax validation only; launcher not executed. |
| Python syntax | `python3 -m py_compile scripts/e2e/friend_lifecycle_driver.py scripts/e2e/test_friend_lifecycle_driver.py` | PASS | Syntax validation only. |
| Frontend suite | `cd desktop && pnpm test` | PASS | Vitest: 12 files, 41 tests. This checkout does not contain the newer parent branch's profile/friend tests; component/mock evidence, not live Tauri UI or IPC. |
| Frontend typecheck | `cd desktop && pnpm typecheck` | PASS | `tsc -b` completed successfully. |
| Production frontend build | `cd desktop && pnpm build` | PASS | Vite transformed 123 modules; built `desktop/dist`. |
| Focused Rust registration regression | `cd desktop && cargo test --manifest-path src-tauri/Cargo.toml friend_lifecycle_commands_are_shared_with_production_handler` | NOT RUN / invalid selection | Cargo exited 0, ran 0 tests (39 filtered out). The regression exists on parent branch `wt/brt-prep-03` at `58f507941`, but that implementation is not in this task branch. No assertion was executed here. Cargo's generated Cargo.lock version change was reverted. |
| Rust production build | Not run | NOT RUN | No production Rust build was performed in this pass. |
| Live UI / live two-peer behavior | Not run | NOT RUN | The runner present in this branch has an unbound driver-port contract and unverified selector/peer MCP assumptions; it launches Tauri directly without `xvfb-run`. No GUI or peer process started; no friendship, messaging, or profile UI acceptance claim. |
| Integrated parent implementation | Compared branch contents; attempted no-commit merge of `wt/brt-prep-03` | NOT INTEGRATED | Parent implementation branch includes the profile/friend UI and shared command handler, but also replaces the E2E runner files with incompatible changes (four add/add conflicts). Merge was aborted; this branch remains unchanged except this report. The runtime integration needs reconciliation before live fixture use. |
| DEBSRV build/run and remote source identity | Not run | NOT RUN | No remote source SHA recorded; no `/home/dan/bin/rb` invocation. |
| Port 4444 serialization / occupancy gate | Not run | NOT RUN | No WebDriver use attempted; port 4444 was not touched or checked. |
| Disposable roots / cleanup | Not run | NOT RUN | Launcher was syntax-checked only; disposable-root creation/removal was not runtime-verified. |

## Contract gaps / next gates

- The launcher does not start a WebDriver server bound to the selected port, and Tauri is not wrapped in `xvfb-run`.
- Driver selectors and separate-peer MCP method names remain unverified assumptions in this branch's runner.
- Parent feature branches are not integrated into this worktree. In particular, the handler-registration regression is absent here and its filter selects zero tests; merging `wt/brt-prep-03` conflicts with the current runner files.
- Therefore the exact remote source, live UI/peer flow, port-4444 lock/occupancy, and disposable-root cleanup all remain NOT RUN.

These are explicit gates, not inferred passes. This report separates component checks from live behavior and makes no acceptance claim for unrun behavior.
