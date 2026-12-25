# Signed loopback updater fixture (native Windows)

This fixture is compiled only for Windows debug test builds with `diagnostics-test`.
It creates an ephemeral minisign key in memory, signs an in-memory ZIP containing
only `Boru/boru-desktop.exe`, serves Tauri updater 2.9.0's `version` / `notes` /
`pub_date` / `platforms.windows-x86_64` manifest from a loopback-only listener,
and starts the normal stable launcher. Tauri's updater verifies the signature
through `UpdaterExt::updater_builder()` and `StagedUpdate::download`; the
fixture does not call `Update::install` or the staging helper directly.

## Native command for `t_aaa936c2`

From `desktop/src-tauri`, using the same checkout and debug build (the staging
seam is intentionally absent when `debug_assertions` is disabled):

```powershell
cargo build --features diagnostics-test
$env:BORU_TEST_CANDIDATE_EXE = (Resolve-Path .\target\debug\boru-desktop.exe).Path
cargo test --features diagnostics-test --lib tests::signed_updater_fixture::outer_launcher_stages_signed_loopback_update -- --exact --nocapture
```

The candidate path must identify the stable `boru-desktop.exe` launcher from
that source revision, not a dummy file. The test reports `FIXTURE STAGED` with
`source_commit`, `candidate_sha256`, journal path, and `native_health=NOT_RUN`.
The private key is never emitted. The test's disposable data root is removed
when the test exits. This fixture result is staging evidence only; it does not
replace the downstream candidate-health, acknowledgement, rollback, or packaged
runtime acceptance. If `BORU_TEST_CANDIDATE_EXE` is absent, the test prints
`FIXTURE NOT RUN` and exits without launching anything.

`cargo test --features diagnostics-test --lib` on non-Windows does not compile
this fixture. Native Windows execution is intentionally **NOT RUN** in this
Linux worktree; `t_aaa936c2` owns that run.
