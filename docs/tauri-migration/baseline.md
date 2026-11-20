# Tauri migration baseline

**Status:** incomplete — baseline build/launch verification is blocked pending access to the requested DEBSRV host.

## Checkout and branch

- Repository: `dmahony/boru` (`origin`); upstream: `n0-computer/iroh-gossip`
- Baseline commit: `92b32603e684850813ad99b44a426f07af20defe`
- Commit subject/date: `fix(ci): keep Cargo.lock in step with the version bump` / 2026-11-19
- Work branch: `wt/t_463610ce`, in isolated worktree `/home/dan/iroh-gossip-chat/.worktrees/t_463610ce`; no work is being performed on `main`.
- Initial `git status --short --branch`: clean (`## wt/t_463610ce`).

## Environment observed

- OS: Linux x86_64, kernel `6.8.0-149-generic` (Ubuntu host; exact distro release not independently queried).
- Rust: `rustc 1.100.0 (0ef1bc386 2026-11-09)`
- Cargo: `cargo 1.100.0 (3acc79c0c 2026-11-05)`
- Repository MSRV: Rust 1.96 (`Cargo.toml`).
- `just` is not installed in the current environment.

## Existing GUI target and feature matrix

- Package: `boru-core` v0.249.4, edition 2021; binary `boru` at `src/bin/boru/main.rs`, required feature `gui`; `default-run = "boru"`.
- Iced GUI: `gui` enables `net` and Iced dependencies. `cargo check --features gui --bin boru` is the raw equivalent of `just check-gui`.
- Other relevant optional features: `terminal`, `video-playback`, `voice-calls`, `video-calls` (implies voice-calls), `screen-sharing`, `dev-ui`, `experimental-vnc`, `wgpu-renderer`, `simulator`, `examples`, `protocol-only`, `test-utils`, `metrics`, `net`.
- Workflow feature examples observed: `.github/workflows/release.yaml` builds `gui`, `gui,video-playback`, and `gui,terminal,voice-calls,video-calls,screen-sharing`; `.github/workflows/build-boru.yml` checks/builds `--all-features`; CI and tests workflows cover feature matrices and protocol-only companion compatibility. Feature names and exact workflow jobs must be re-audited as they evolve.

## Build and launch verification

Requested command on the project build host: `just check-gui` (or `cargo check --features gui --bin boru` if `just` is unavailable). A live Iced launch smoke should follow successful build on DEBSRV with its desktop/display environment.

**Not run:** The requested build-host connection was attempted using `ssh -o BatchMode=yes -o ConnectTimeout=8 DEBSRV ...` and failed: `ssh: connect to host debsrv port 22: No route to host`. This means neither the GUI build nor launch acceptance criterion is verified. `just check-gui` cannot run in the current environment because `just` is absent. Do not treat this document as a passing baseline until those checks are repeated on DEBSRV and their outputs recorded here.

## Commands and evidence

- `git status --short --branch`: clean before this documentation change; branch was `wt/t_463610ce`.
- `git rev-parse HEAD`: `92b32603e684850813ad99b44a426f07af20defe`.
- `rustc --version`, `cargo --version`, `uname -a`: values above.
- CI source reviewed: `.github/workflows/ci.yaml`, `tests.yaml`, `build-boru.yml`, `release.yaml`, `docs.yaml`, `simulation.yaml`.
