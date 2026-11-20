# Tauri/React migration baseline

## Repository and branch

- Repository: `/home/dan/iroh-gossip-chat` (`origin`: `dmahony/boru`; upstream: `n0-computer/iroh-gossip`).
- Default branch: `main` (local `main` is checked out at `92b32603e684850813ad99b44a426f07af20defe`; `origin/main` currently resolves to `c0b55a37eeffb2fe59b92093d36bc8a4eb15ff94`).
- Migration branch: `migration/tauri-react`, created in the dedicated task worktree; baseline SHA: `92b32603e684850813ad99b44a426f07af20defe` (`fix(ci): keep Cargo.lock in step with the version bump`). No source changes are made to `main`.
- The migration branch starts from the local `main` commit. At capture time this local checkout is ahead of `origin/main`; keep that distinction visible when comparing later CI results.

## Platform and toolchain

- Build host: DEBSRV, Debian GNU/Linux, x86_64, kernel `6.1.0-56-amd64`.
- DEBSRV toolchain: `rustc 1.97.1 (8bab26f4f 2026-07-14)`, `cargo 1.97.1 (c98079c0c 2026-06-30)`, `just 1.59.0`.
- Repository declares Rust edition 2021 and MSRV 1.96 (`Cargo.toml` `rust-version`; `AGENTS.md`). CI's `build-boru.yml` uses Rust 1.96 on Ubuntu 24.04 and Windows 2022.

## Existing application and feature matrix

- The existing desktop application is the `boru` binary at `src/bin/boru/main.rs`, required feature `gui`; it is the default run target. GUI includes `net` and Iced dependencies.
- Cargo defaults: `net`, `metrics`, `gui`, `wgpu-renderer`.
- `just check-gui` runs `cargo check --features gui --bin boru`.
- Other existing recipes: `just build-gui` (`cargo build --features gui --bin boru`), `just build-gui-release` (`cargo build --features gui --bin boru --release`), `just lint-gui`, and `just test-gui`.
- Optional feature groups include `voice-calls`, `video-calls` (implies voice), `screen-sharing`, `video-playback`, `terminal`, `simulator`, `test-utils`, and developer-only `dev-ui`. `wgpu-renderer` enables `iced/wgpu`; disable it for the tiny-skia CPU renderer.
- CI `build-boru.yml` checks `cargo check --bin boru --all-features` on Ubuntu 24.04 and Windows 2022; non-PR builds also build release binaries with all features on both platforms. See `.github/workflows/build-boru.yml` for platform packages and the Linux system dependencies.

## Baseline verification

- `git status --short --branch` was clean when the migration branch was created.
- `just check-gui` completed successfully on DEBSRV (`Finished dev profile`), with existing compiler warnings.
- Important checkout caveat: DEBSRV's `/home/dan/iroh-gossip-chat` was on `main` at `c0b55a37eeffb2fe59b92093d36bc8a4eb15ff94` during that check, while this migration branch is at `92b32603e684850813ad99b44a426f07af20defe`. Therefore the successful check establishes the existing Iced app builds on the DEBSRV main checkout, but is not a build of the precise migration branch SHA. No GUI launch was attempted on the build server; this baseline makes no launch claim.

## Reproduction

Run from the repository root on DEBSRV:

```sh
just check-gui
# Equivalent: cargo check --features gui --bin boru
just build-gui
# Optional run where a desktop display is available:
cargo run --features gui --bin boru
```
