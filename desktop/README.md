# Tauri desktop development

The frontend lives in `desktop/`; it is intentionally separate from the existing Iced GUI.

## Toolchain and commands

Use Node.js 20.19+ or 22.12+ (Vite 7 requirement), Corepack/pnpm 10.23.0, and Rust 1.96+ (the workspace MSRV in the root `Cargo.toml`). The exact JavaScript dependencies are pinned in `package.json` and `pnpm-lock.yaml`.

```sh
cd desktop
corepack pnpm install --frozen-lockfile
corepack pnpm lint
corepack pnpm typecheck
corepack pnpm format:check
corepack pnpm test
corepack pnpm build
```

`just check-tauri` runs the Tauri Rust check; `just test-tauri` runs its tests. `just check-gui` remains the Iced GUI check. Rust failures propagate as nonzero exit codes, as do all pnpm scripts.

## Native prerequisites

- **Windows:** Microsoft C++ Build Tools (MSVC) with the Desktop development with C++ workload, WebView2 Runtime, and Rust's `stable-x86_64-pc-windows-msvc` target.
- **Linux:** `build-essential`, `curl`, `wget`, `file`, `libssl-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, plus the GTK/WebKitGTK development packages for the distribution (Tauri 2 currently uses WebKitGTK 4.1; Debian/Ubuntu package names include `libgtk-3-dev` and `libwebkit2gtk-4.1-dev`).
- **macOS:** Xcode Command Line Tools (`xcode-select --install`); install the Rust target matching the host architecture.

See the official Tauri prerequisites for current distro-specific package names: https://v2.tauri.app/start/prerequisites/ . The existing Iced application and its dependencies are unchanged.
