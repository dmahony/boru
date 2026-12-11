# Friend lifecycle integration evidence

Run date: 2026-12-11. Worktree branch: `wt/t_7a94a691`. Source commit before test execution: `fd81d23f58cd79dc9027d7a02a0f584a9696d262` (after the scaffold commit was cherry-picked).

## Evidence rows

| Layer | Command / observation | Result | Counts and limitation |
|---|---|---|---|
| Runner component tests | `python3 -m unittest scripts/e2e/test_friend_lifecycle_driver.py -v` | PASS | 3 tests: required-controls success, required-controls fail-closed, bypass rejection assertion. Tests exercise helper logic only. |
| Shell syntax | `bash -n scripts/e2e/friend_lifecycle_two_peer.sh` | PASS | Syntax validation only; launcher was not executed. |
| Python syntax | `python3 -m py_compile scripts/e2e/friend_lifecycle_driver.py scripts/e2e/test_friend_lifecycle_driver.py` | PASS | Syntax validation only. |
| Frontend component suite | `cd desktop && pnpm test` | PASS | Vitest: 12 files, 41 tests. Component/mock evidence, not live Tauri UI or IPC. |
| Frontend typecheck | `cd desktop && pnpm typecheck` | PASS | `tsc -b` completed successfully. |
| Production frontend build | `cd desktop && pnpm build` | PASS | Vite transformed 123 modules; built `desktop/dist`. |
| Alias persistence Rust regression | `cd desktop && cargo test --manifest-path src-tauri/Cargo.toml profile_alias_survives_runtime_reopen` | NOT RUN / invalid selection | Cargo exited 0 but ran 0 tests, with 39 filtered out. No alias persistence assertion was executed in this source snapshot. The predecessor's reported test is not present in this worktree. |
| Live UI / live two-peer behavior | Not run | NOT RUN | Driver selectors and peer MCP method names are unverified placeholders; launcher does not start a WebDriver server on its chosen port and directly launches Tauri without `xvfb-run`. No GUI or peer process was started; no friendship, messaging, or profile UI acceptance claim is made. |
| DEBSRV build/run and remote source identity | Not run | NOT RUN | Since the live fixture contract is incomplete, no remote build/run was attempted. No remote source SHA is claimed. |
| Port 4444 serialization / occupancy gate | Not run | NOT RUN | No WebDriver use was attempted; therefore no fixed-port listener was touched. |
| Disposable roots / cleanup | Not run | NOT RUN | Launcher was syntax-checked, not executed; disposable-root creation/removal was not runtime-verified. |

## Contract gaps requiring a separate integration/run-gate update

- `DRIVER_PORT` is dynamically selected, but `tauri-driver`/`WebKitWebDriver` is never launched or bound to it.
- Tauri is started directly, not through `xvfb-run`.
- Driver selectors and peer MCP method names are placeholders and have not been reconciled with the implemented UI/API.
- The predecessor implementation results are not all present in this branch snapshot; specifically the advertised alias persistence test is absent and the requested filter selects zero tests.

These are explicit gates, not inferred passes. This report separates component checks from live behavior and does not imply user acceptance.
