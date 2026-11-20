# Pre-migration regression gate

**Baseline revision:** `92b32603e684850813ad99b44a426f07af20defe`
**Build host:** `ssh debsrv`, detached worktree `/home/dan/boru-baseline-92b32603`
**Run date:** 2026-11-21
**Purpose:** capture the Iced-era baseline before introducing the Tauri/React frontend. Run all commands from the repository root. Do not reformat unrelated files as part of migration work; treat baseline formatting findings separately.

## Required automated gate

Run on the migration base revision and again on each candidate migration commit:

```sh
cargo fmt --all -- --check
just ci-gui
```

`just ci-gui` expands to:

```sh
cargo check --features gui --bin boru
cargo clippy --features gui --bin boru
cargo test --features gui
```

The GUI gate is the minimum regression gate; do not replace it with a Tauri-only build. Keep protocol/core and SQLite tests in the gate because the UI migration must not alter network behavior or stored data.

## Captured baseline results

| Check | Command | Result |
|---|---|---|
| Format | `cargo fmt --all -- --check` | **FAIL (pre-existing)** on exact base SHA. rustfmt emitted extensive diffs in existing Rust files across `benches/`, `src/bin/boru/`, and `tests/`; no files were changed. Reproduce from the repository root. |
| GUI CI | `just ci-gui` | **BLOCKED/FAIL on host capacity**, not a migration regression. The recipe reached `lint-gui` after check; Clippy emitted 483 warnings, then rustc failed writing its incremental query cache with `No space left on device`. DEBSRV `/` was 468G total, 444G used, 0 available (100%). `test-gui` did not run in this recorded invocation. |
| Two-peer E2E | Manual procedure below | **Not run**: no two-peer GUI environment was available on the build host. |
| SQLite reopen/compatibility | Procedure and focused test command below | **Not run separately**: the full test recipe was blocked before `test-gui`; no outcome is inferred. |

The earlier baseline handoff reported `just check-gui` passing on DEBSRV's main checkout at `c0b55a37eeffb2fe59b92093d36bc8a4eb15ff94`, not this baseline SHA. This task created a detached worktree at the exact baseline SHA; do not treat that earlier check as evidence for this revision. A separate parent handoff also reported a successful check with the same SHA caveat.

### Reproduction / remediation

After an operator restores adequate free space on DEBSRV (do not delete unrelated user data or caches without authorization), use:

```sh
cd /home/dan/boru-baseline-92b32603
cargo fmt --all -- --check
just ci-gui
```

Record format as a known baseline issue until resolved in a separately scoped formatting change. Capture each gate command's exit status and test summary. Never classify a host `ENOSPC` failure as a source regression.

## Focused protocol and persistence checks

Run these after `cargo test --features gui` can complete; they exercise existing regression suites without changing production data:

```sh
cargo test --features gui --test test_storage_integration
cargo test --features gui --test test_reconnect_recovery
cargo test --features gui --test test_sync_after_downtime
```

Then run the full `cargo test --features gui`. The integration tests use test fixtures/temp stores; keep those tests in CI and require successful summaries, not just compilation. If names change, inspect `tests/` and update these invocations rather than silently omitting coverage.

## Two-peer send / acknowledgement / persistence smoke (manual E2E)

Use two isolated test accounts/profiles and disposable data directories on two peers. Prefer same-LAN direct connectivity; do not reuse a user's real profile/database. Record app revision, OS, peer IDs (redacted in shared reports), and test timestamp.

1. Start peer A and peer B with the baseline Iced GUI and distinct empty data directories. Wait until both report ready and connected in the same room/conversation.
2. A sends a unique marker such as `BRT004-A-<UTC timestamp>-<random suffix>`. Verify B renders it exactly once with A's sender identity; verify A has the expected queued/sent/delivered state and then the acknowledgment state supported by the build. Record the observed label, not an assumed one.
3. B sends a distinct `BRT004-B-...` marker. Verify A renders it exactly once and B receives the corresponding acknowledgment/state transition. This reverse direction is mandatory.
4. Close both apps cleanly. Restart both against the same disposable data directories and reopen the same conversation. Verify received/sent content and delivery state persist as implemented, and that reopening does not duplicate messages.
5. Inspect each disposable SQLite database using the app's existing store APIs or read-only SQLite inspection. Confirm rows/messages survive reopen and schema/user_version remains valid. Do not edit or migrate a real user database during this smoke.
6. Save a redacted log/screenshot and the test result. Any missing, duplicated, unacknowledged, or non-persisted marker is a failure; distinguish transport/peer lifecycle from persistence, and retain logs for diagnosis.

No evidence from this manual flow is claimed until it has actually been run on two peers.

## CI policy before migration code

- Required on every change: `cargo fmt --all -- --check` and `just ci-gui` on DEBSRV at the exact tested SHA.
- Required before/after changes touching messaging, delivery, or persistence: the three focused integration commands above; run the two-peer smoke for user-visible transport/delivery changes and SQLite reopen smoke for persistence/schema changes.
- Any baseline failure must be recorded with exact command, SHA, environment, failure summary, and whether it is source, test, infrastructure, or intentionally skipped. Do not accept a new failure as pre-existing without a baseline reproduction.
- No user data migration, networking, cryptography, or identity changes are in scope for the UI migration. Keep the Iced build/test path operational throughout.
