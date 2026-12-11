# Desktop profiling run record

## Runtime attempt

This record captures the runtime-profile attempt from task `t_79160a2e`; it is deliberately not a performance benchmark report. No runtime IPC samples or visible interactive workload were obtained.

- **Source revision:** `930c0da17633d2e2bef8b293fda073a7865dbb1c`
- **Host/OS:** host `7070`, x86_64 Linux, Ubuntu 24.04.5 LTS, kernel `6.8.0-155-generic`
- **Integrated binary:** offline Tauri build passed; SHA-256 `f36ad3da0866f2b32b6eb7941885e8e5cee54058d2fba657a66371fd122fb71a`.
- **Frontend verification:** 14 Vitest files / 45 tests passed; frontend build and TypeScript typecheck passed.
- **Cargo check:** strict `--locked` check was blocked because the lockfile was stale (would resolve `boru-core` 0.262.0 to 0.263.0). An offline check passed with a one-package lock refresh; the original clean lock was restored afterwards.

### Commands

The recorded verification commands were:

```sh
pnpm --dir desktop test
pnpm --dir desktop build
pnpm --dir desktop typecheck
cargo check --locked --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop
cargo check --offline --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop
cargo build --offline --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop
```

The offline check/build were performed against the integrated Tauri project. The locked check failure and temporary lock refresh are described above; do not treat the temporary-refresh check as a clean `--locked` pass.

The exact isolated-profile launch was:

```sh
env HOME=<fresh scratch>/home XDG_DATA_HOME=<fresh scratch>/xdg-data XDG_CONFIG_HOME=<fresh scratch>/xdg-config BORU_TAURI_IPC_METRICS=1 timeout 25s xvfb-run -a desktop/src-tauri/target/debug/boru-desktop
```

`<fresh scratch>` was `/home/dan/.hermes/profiles/codex-coder/cache/scratch/boru-profile-run-1796892160`; all three HOME/XDG directories were fresh and disposable. The run did not create profile files. No existing user profile was reused or inspected.

### Workload and observations

- **Interactive room verification:** NOT RUN. No verified Tauri room-creation path or WebDriver was available, and the isolated launch did not produce a visible window.
- **Isolated app launch:** timed out (exit 124), with empty stdout/stderr and no profile files created.
- **Deterministic 10,000-message rendered fixture:** NOT RUN. The development-only fixture is opt-in via `VITE_MESSAGE_PROFILE_FIXTURE=1` and `?disposable-profile=1`; it generates 10,000 in-memory rows with deterministic IDs/content and has an invokable route open/close cycle workload. No rendered frame/status with 10,000 articles was verified. No fixture payload/output byte size was measured. The launch used the production binary and no dev Tauri/WebDriver route was available; `tauri-driver` and `WebKitWebDriver` were absent.
- **Route open/close workload:** NOT RUN; it depends on verifying a committed fixture frame, which was not achieved.
- **IPC instrumentation:** frontend aggregation is enabled at build time with `VITE_BORU_IPC_METRICS=1`; Rust event aggregation is enabled at runtime with `BORU_TAURI_IPC_METRICS=1`. Scope includes explicit frontend invoke wrappers in `main.tsx`, `uiPreferences.ts`, `dialogs.tsx`, `room-client.ts`, `media-client.ts`, frontend listeners for `boru://ui-event` and `boru://resnapshot-required`, and two Rust event-emission paths. Direct Tauri command dispatch and paths bypassing wrappers are not instrumented. Metrics aggregate static labels, counts, elapsed durations, and byte totals; payload contents are not retained.
- **Runtime IPC measurements:** NOT RUN. Sample count: none; latency: none; payload sizes: none. There was no runtime snapshot reader available in this attempt, and the app did not reach an observable interactive state. No measurements are inferred from tests or build results.

### Fixture distinction

The Rust hermetic test fixture in `desktop/src-tauri/src/test_fixture.rs` is separate from the unrun rendered-profile workload. It seeds two group conversations, two contacts, one dark-theme setting, and **1,200** deterministic signed messages in a temporary profile with relay, mDNS, and DHT disabled. This is test inventory, not evidence that a 10,000-message UI fixture was rendered or benchmarked; the source does not give a measured serialized fixture size.

## Remaining NOT RUN / blockers

1. Interactive room creation and two-way room interaction: no verified creation path or WebDriver; launch remained invisible.
2. 10,000-message rendered fixture: no verified rendered frame.
3. Route open/close workload: fixture frame prerequisite unmet.
4. Runtime IPC sample counts, latency, and payload sizes: no runtime snapshot reader and no observable runtime session.
5. Reproduction of the isolated profile setup: exact launch command/path were not included in the runtime handoff.

No performance conclusion can be drawn from this attempt. A successful compile or unit test does not establish runtime responsiveness or IPC performance.

## Current task status (2026-12-11)

Integrated profiling fixture source: `0eff8431db7a46d1a06416d475d19a9e48534d97`. The fixture panel now wraps the fixture `RoomView` in React `Profiler` and exposes a JSON output (`#message-profile-render-observations`) containing React commit phase, `actualDuration`, start/commit timestamps, and total route workload elapsed time. These are React commit observations, not browser paint timings. This is dev-fixture-only instrumentation; it does not alter production behavior. Cycle count and elapsed time are deterministic workload parameters, but commits occur asynchronously and must be interpreted as observed React commits rather than exact per-cycle paint.

A fresh runtime run and resulting IPC measurements have not yet been captured for this instrumentation revision. Existing run3c values above are historical and must not be attributed to this source. Real IPC aggregate command metrics from run3c were present, but event-handler samples were zero and Rust-side metrics were not exposed. The current run's IPC payload sizes/latencies, per-cycle UI observations, browser paint, and event samples: **NOT MEASURED** until the fresh run is performed and its redacted result is appended here.
