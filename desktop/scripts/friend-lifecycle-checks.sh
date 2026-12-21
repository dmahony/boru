#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT/desktop"
printf '%s\n' 'Running frontend component suite (Tauri invoke is mocked in Vitest)...'
pnpm test
printf '%s\n' 'Running isolated Rust IPC/state regression (temporary fixture; not a two-process live E2E)...'
cargo test --manifest-path src-tauri/Cargo.toml --lib friend_lifecycle_commands_enforce_blocking_and_typed_errors
printf '%s\n' 'PASS: component and isolated Rust IPC/state suites. This command does NOT claim live two-peer React/Tauri E2E.'
