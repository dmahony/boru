# Friend lifecycle integrated run-gate evidence

**Historical report superseded by the final exact-source acceptance recorded in `friend-lifecycle-live-e2e-evidence.md` (2026-12-29).** Its earlier local-only status remains useful provenance but is no longer the latest acceptance state. The final independent DEBSRV run passed 23/23 steps, including remote DM receipt, and completed cleanup; source `e098595cfcea2f3a7d49ed9f557d2e937b88b637`, tree `89a841198f419e2a600a5e2752c96e873c02268e`. Separate native-Iced two-peer parity is still not verified.

## Source/integration

- Starting task branch: `ea035e495ae0bcf9bca2fe1d4b9563ffc1c7383d`.
- Integrated parent: `wt/brt-prep-03` at `58f507941088a575b71b963d2a792dc596ec1c12`.
- Shared merge base: `093535a16f76928bbd1d73ecbe2c5d487d0ea5fe`.
- The branches diverged; integration is a normal merge (not a fast-forward). The merge retained the task-branch `scripts/e2e/friend_lifecycle_evidence.md` byte-for-byte: SHA-256 `4337f785a971203209d62f82ab9f06a7692e83e2fbc77f1a04717c53afbd01d1` before and after conflict resolution.
- Integration imports the parent implementation and runner contract, resolving the three runner/readme/test conflicts to the bounded React/Tauri invitation-and-acceptance slice. The shared evidence file above was deliberately not replaced.
- Integrated merge commit / exact local source SHA: `13957a5a990ec62cc5f76103c00b3fd65525489e`.
- No remote source SHA or remote binary SHA was recorded.

## Local verification (actual commands and results)

| Command | Result |
|---|---|
| `python3 -m unittest scripts/e2e/test_friend_lifecycle_driver.py -v` | PASS: 6 tests |
| `python3 -m py_compile scripts/e2e/friend_lifecycle_driver.py scripts/e2e/test_friend_lifecycle_driver.py` | PASS |
| `python3 scripts/e2e/friend_lifecycle_driver.py --help` | PASS; usage lists the mandatory binary, artifact, remote source SHA, and remote binary SHA arguments. No app was started. |
| `git diff --check` | PASS |
| `cd desktop && pnpm test` | PASS: 13 files, 48 tests |
| `cd desktop && pnpm typecheck` | PASS |
| `cd desktop && pnpm build` | PASS: Vite transformed 124 modules; emitted `desktop/dist/assets/index-B0gVrsp5.js` (426.13 kB) and `index-C4hEB76p.css` (14.08 kB). |
| `cargo test --manifest-path desktop/src-tauri/Cargo.toml friend_lifecycle_commands_are_shared_with_production_handler -- --exact --nocapture` | NOT RUN: incorrect exact filter selected 0 tests (47 filtered); exit status was 0, but no assertion ran. |
| `cargo test --manifest-path desktop/src-tauri/Cargo.toml friend_lifecycle_commands_are_shared_with_production_handler -- --nocapture` | PASS: 1 test, 46 filtered; `tests::friend_lifecycle_commands_are_shared_with_production_handler`. |
| `cargo build --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop` | PASS: debug production binary build completed. Existing dependency warning: deprecated `noq_proto::TransportConfig::send_fairness`. |

The frontend build output was generated in ignored `desktop/dist` (timestamp 2026-12-27 09:37 +1100); Cargo used the workspace's pre-existing ignored `desktop/src-tauri/target` directory (timestamp 2026-12-26) and updated it. This is an artifact-location deviation from the task instruction; the pre-existing target directory was preserved to avoid deleting prior build state. The focused Rust test type-checks the production Wry handler registration and exercises the shared mock harness. It does not establish two-process delivery or live WebView-to-Rust behavior. The React tests mock Tauri IPC.

## Acceptance rows

| Acceptance row | Evidence/result | Status |
|---|---|---|
| Distinct fresh live identities and isolated roots | Not launched in this run. | NOT RUN |
| Live React UI creates/submits invitation | Component tests and source-backed runner only; no live WebView execution. | NOT RUN (component evidence only) |
| Invitation transport reaches peer and request appears | No live peer transport/state readback. | NOT RUN |
| Live UI acceptance and confirmation delivery | Component and isolated handler tests only. | NOT RUN |
| Decline lifecycle | Outside the integrated runner's bounded invitation/acceptance slice. | NOT RUN |
| Blocking and JavaScript-originated bypass rejection | Not exercised by this runner. | NOT RUN |
| Direct-message start and delivery | Not exercised by this runner. | NOT RUN |
| Close/reopen persistence through live UI/IPC | Not exercised by this runner. | NOT RUN |
| WebDriver ownership, ports 4444/4445, process cleanup, disposable-root removal | No live runner started; no cleanup outcome exists. | NOT RUN |
| DEBSRV exact source SHA and matching binary SHA | No remote build/provenance check performed. | NOT RUN |

## Live-run gate

Task `t_cb3ed1f3` was still running when this report was prepared and owns a separate DEBSRV run. The required serialization gate therefore forbids starting this task's WebDriver scenario. Ports 4444/4445 were not checked immediately before launch because no launch was attempted. No process was attached to or stopped, no live identities were created, no relationship state was changed, and no cleanup is claimed. Re-evaluate the separate task's terminal state and cleanup, then verify exact DEBSRV source and binary hashes and free/owned port state before any future live execution.

**No full friend-lifecycle acceptance claim is made.**
