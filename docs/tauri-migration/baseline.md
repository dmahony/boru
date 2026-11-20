# Tauri migration baseline

**Status:** verified — the existing Iced GUI checks, builds, and remains running in a headless X11 smoke session. No application source or migration changes were made for this baseline.

## Checkout and branch

- Repository: `dmahony/boru` (`origin`); upstream: `n0-computer/iroh-gossip`
- Audit base commit: `92b32603e684850813ad99b44a426f07af20defe` (`fix(ci): keep Cargo.lock in step with the version bump`, 2026-11-19)
- Documentation commit: `b324bf1137bba4b3ad51fa00e0ea632d48e4dd46` (`docs: record Tauri migration baseline`)
- Work branch: `wt/t_463610ce`, isolated worktree `/home/dan/iroh-gossip-chat/.worktrees/t_463610ce`; no work was committed directly to `main`.
- Build host checkout: `/home/dan/iroh-gossip-chat` on DEBSRV, clean at `c0b55a37eeffb2fe59b92093d36bc8a4eb15ff94` (`origin/main`). The DEBSRV checkout is the audited clean project baseline used for build and launch validation; it is distinct from this documentation worktree.

## Environment observed (DEBSRV)

- OS: Debian GNU/Linux x86_64, kernel `6.1.0-56-amd64` (`Linux debsrv`).
- Rust: `rustc 1.97.1 (8bab26f4f 2026-07-14)`.
- Cargo: `cargo 1.97.1 (c980f4866 2026-06-30)`.
- Just: `just 1.59.0`.
- Repository MSRV: Rust 1.96 (`Cargo.toml`).

## Existing GUI target and feature matrix

- Package: `boru-core` v0.249.4, edition 2021; binary `boru` at `src/bin/boru/main.rs`, required feature `gui`; `default-run = "boru"`.
- Iced GUI: `gui` enables `net` and Iced dependencies. `cargo check --features gui --bin boru` is the raw equivalent of `just check-gui`.
- Other relevant optional features: `terminal`, `video-playback`, `voice-calls`, `video-calls` (implies voice-calls), `screen-sharing`, `dev-ui`, `experimental-vnc`, `wgpu-renderer`, `simulator`, `examples`, `protocol-only`, `test-utils`, `metrics`, `net`.
- Workflow feature examples observed: `.github/workflows/release.yaml` builds `gui`, `gui,video-playback`, and `gui,terminal,voice-calls,video-calls,screen-sharing`; `.github/workflows/build-boru.yml` checks/builds `--all-features`; CI and tests workflows cover feature matrices and protocol-only companion compatibility. Feature names and exact workflow jobs must be re-audited as they evolve.

## Build and launch verification

Commands were run remotely on DEBSRV in the clean checkout at `c0b55a37eeffb2fe59b92093d36bc8a4eb15ff94`:

- `just check-gui` — succeeded, `Finished dev profile` with 0 errors and 246 existing warnings (30.67s on the initial verification).
- `just build-gui` — succeeded, `Finished dev profile` with 246 warnings and 0 errors (3m 11s on the fresh build).
- `timeout 15s xvfb-run -a cargo run --features gui --bin boru` — launched the GUI process (`Running target/debug/boru`) and remained running until the 15-second timeout (exit 124), confirming the app did not immediately exit or crash in headless X11. This verifies process startup, not visual correctness or interactive flows.

No Rust/application source changes were made by these checks. The 246 compiler warnings are pre-existing and are not treated as errors.

## Commands and evidence

- Local worktree `git status --short`: clean before updating this document; branch `wt/t_463610ce`.
- Local worktree `git rev-parse HEAD`: `b324bf1137bba4b3ad51fa00e0ea632d48e4dd46` before this evidence update.
- DEBSRV commands: `rustc --version`, `cargo --version`, `just --version`, `uname -a`, `git rev-parse HEAD`, `git status --short`, `just check-gui`, `just build-gui`, and the Xvfb launch smoke above.
- CI source reviewed: `.github/workflows/ci.yaml`, `tests.yaml`, `build-boru.yml`, `release.yaml`, `docs.yaml`, `simulation.yaml`.
