# Desktop frontend build selection

Boru currently has two independent desktop targets. Keep them separate until an
explicit migration cutover:

| Frontend | Cargo package / target | Build/check | Run |
|---|---|---|---|
| Legacy Iced | workspace package `boru-core`, bin `boru`, feature `gui` | `just check-gui` | `cargo run` (preserved default) |
| Tauri | `desktop/src-tauri` package `boru-desktop` | `cargo check --manifest-path desktop/src-tauri/Cargo.toml` | `cd desktop && pnpm tauri dev` |

The Iced target owns the `boru` command-line options, log setup and Iced
startup. Do not change the root package's `default-run = "boru"`, default
features, or `[[bin]]` while the Iced frontend is the production reference.
The simulator remains a separate `sim` binary (`cargo run --bin sim
--features simulator`); its feature and target must not acquire desktop GUI
requirements. Existing test targets and feature gates remain unchanged.

The Tauri crate depends on `boru-core` with default features disabled and
`net` enabled, and owns one `DesktopRuntime` in Tauri-managed state. It must not
link or launch the Iced binary, or add Iced GUI dependencies to the Tauri
crate. Conversely, normal `cargo run` must not start a second Tauri runtime.
The runtime starts once during Tauri setup and is stopped on application exit.

The Tauri frontend is an independent shell/build target; its Rust crate being
buildable does not imply that all Iced commands or UI behavior have migrated.
Only change the default executable after the Tauri UI has implemented the
required command surface and both targets have been built and exercised in CI.
