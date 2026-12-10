# Tauri runtime profiling status

## Verified environment and source

- Revision: `093535a16f76928bbd1d73ecbe2c5d487d0ea5fe` (worktree `wt/t_a79b105c` before these profiling-support edits)
- Host: DEBSRV `7070`, x86_64 Linux, Ubuntu 24.04.5 LTS, kernel `6.8.0-149-generic`
- Xvfb runner available at `/usr/bin/xvfb-run`.

## Reproduction / checks completed

From `desktop/`:

```sh
pnpm test
pnpm build
```

Observed: 12 test files, 41 tests passed; TypeScript/Vite production build passed (JS 417.95 kB, gzip 126.82 kB). Earlier run on this exact source revision also passed:

```sh
cargo check --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop
cargo build --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop
```

The debug binary build completed in 3m15s. `xvfb-run pnpm tauri build --bundles deb` exceeded a 420-second tool timeout; no release artifact was produced. Running the debug binary with isolated `XDG_DATA_HOME`, `XDG_CONFIG_HOME`, and `XDG_CACHE_HOME` reached a visible first-run welcome/profile-creation screen. No identity/profile was created, and no existing user data was touched.

## Fixture and instrumentation status

The Rust test-only fixture in `desktop/src-tauri/src/test_fixture.rs` is hermetic and network-isolated. It seeds two rooms and **1,200** deterministic signed messages in a temporary profile (`SEED_LONG_TOTAL = 1_200`). This is test-only, not available to the integrated GUI, and is not a 10,000-message runtime fixture.

This revision adds opt-in aggregate IPC timing/serialized-size counters in `desktop/src/room-client.ts`, enabled only when the webview URL contains `?boru-profile`. It keeps no argument/result values and emits/logs no payload contents. The measured call scope is limited to APIs routed through that module; most current GUI calls use direct `@tauri-apps/api/core` imports, and Tauri events are not instrumented. Thus it is not yet complete IPC/event coverage. No runtime samples were collected; counts, latency and payload-size results are **NOT RUN**.

## NOT RUN / gaps

- Integrated release binary: **NOT RUN** (bundle build timed out).
- Isolated GUI profile bootstrapped to an interactive room: **NOT RUN**. The only verified GUI state was the welcome/profile screen. Creating an isolated test identity was not completed.
- Deterministic 10,000-message runtime fixture: **NOT RUN** (only 1,200 test-only rows currently exist).
- Callable in-app route-open/close workload and React rerender counts: **NOT RUN**.
- IPC/event sample counts, latency percentiles and payload-size measurements: **NOT RUN**. The added room-client counters have not been exercised in a Tauri session and do not cover direct invokes or events.
- Media/transfers workload: **NOT RUN**.

Do not infer product performance or optimizations from these checks. Runtime claims remain blocked until the missing in-app fixture, complete instrumentation, disposable identity bootstrap, and interactive-room session are implemented and measured.
