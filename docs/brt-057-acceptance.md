# BRT-057 invitation ingress acceptance record

**Outcome: BLOCKED — not accepted.** The reviewed Tauri invitation ingress is conflict-resolved and committed on task branch `wt/t_d69d3ede`; the integrated source was compiled/tested on DEBSRV through the repository's `rb` remote-build workflow. Required native cold/warm OS delivery, full adversarial/fuzz matrix, runtime side-effect/log acceptance, and end-to-end CLI checks were not run; compile/unit success is not full DEBSRV acceptance.

## Check ledger

| Check | Status | Evidence / limitation |
|---|---|---|
| Conflict-aware integration of reviewed ingress | PASS | Merged reviewed implementation `291fb94b88305c8954a9e3ddd63bad05501151d6` into task branch `wt/t_d69d3ede`; resolved `desktop/src-tauri/src/lib.rs` and `src/desktop_runtime.rs` to retain peer-seeded room join lifecycle and both invitation/runtime IPC handlers. Applied verifier's small frontend fix: remove staged invitation only after successful acceptance, so backend errors remain visible and retryable. |
| DEBSRV Rust Tauri check | PASS | `rb check --manifest-path desktop/src-tauri/Cargo.toml` — exit 0; ran after source sync by `rb` to DEBSRV. Warnings only from upstream Iroh deprecated `send_fairness`. |
| DEBSRV Tauri debug build | PASS (compile only) | `/home/dan/bin/rb build --manifest-path desktop/src-tauri/Cargo.toml` — exit 0; finished debug profile in 2m 09s on isolated remote build slot. This does not deploy or launch the desktop. |
| DEBSRV Tauri unit tests | PASS | `rb test --manifest-path desktop/src-tauri/Cargo.toml --lib` — 44 passed, 0 failed. Includes `invitation_staging` shared ingress and safe-metadata/one-shot staged value tests. |
| DEBSRV strict ingress tests | PASS (unit scope) | `/home/dan/bin/rb test --lib --features net invitation_ingress --no-fail-fast` — exit 0; 4 passed, 0 failed (3,055 filtered). Covers valid managed2, wrong identity/legacy/unsigned rejection, duplicate/unknown URI parameters, malformed percent escapes/NUL/fragment/ambiguous query, URI oversize, wrong extension, invalid UTF-8/multiline/whitespace file content, and file oversize. Parser-unit results are not native OS event evidence. |
| `git diff --check` | PASS | Ran after merge conflict resolution; no whitespace errors. |
| Frontend invitation confirmation tests | PASS | `pnpm test -- invitation-confirmation.test.tsx` — 15 files / 50 tests passed (including 4 invitation confirmation tests). |
| Frontend TypeScript check | PASS | `pnpm typecheck` — exit 0. |
| Isolated DEBSRV GUI startup probe | BLOCKED (not ready) | Built artifact `/media/4TBA/boru-build/work-target-0/debug/boru-desktop`, SHA-256 `ecac6597b5852dc00fa33e3ef1f1af5bdbbbc563f32ba996946835178b4bd46c`. Ran `xvfb-run -a dbus-run-session -- env HOME=/media/4TBA/boru-build/brt057-isolated-run/home XDG_DATA_HOME=/media/4TBA/boru-build/brt057-isolated-run/data XDG_CONFIG_HOME=/media/4TBA/boru-build/brt057-isolated-run/config XDG_CACHE_HOME=/media/4TBA/boru-build/brt057-isolated-run/cache WEBKIT_DISABLE_COMPOSITING_MODE=1 timeout 20s /media/4TBA/boru-build/work-target-0/debug/boru-desktop`. Invocation did not return before the outer 60s tool timeout; a subsequent process probe found no app/Xvfb process. Captured log contains portal/FUSE errors (`fuse init failed: Can't mount path /run/user/1000/doc`) and D-Bus session teardown warnings. No URI/file event was injected; no readiness or app-state evidence. |
| Cold-start/warm-start OS delivery, one-link/one-action | BLOCKED | No native URI/file event was injected into a ready DEBSRV desktop process; source wiring and unit staging are not runtime event evidence. |
| Malformed URI, duplicate/unknown parameters, invalid encoding, oversized/hostile input | BLOCKED (full matrix) | Parser unit tests cover representative malformed shape and encoding; the complete required adversarial matrix was not run end-to-end against the deployed desktop. |
| Fuzz coverage | BLOCKED (target added; run failed) | Added `fuzz/fuzz_targets/invitation_ingress.rs` to drive both URI and file parsers with arbitrary bytes and selected identity. Installed `cargo-fuzz v0.13.2` task-locally. `cargo fuzz list` exited 0 but returned no targets; `cargo +nightly fuzz run invitation_ingress /home/dan/.hermes/profiles/codex-coder/cache/scratch/brt057-corpus -- -max_total_time=20 -print_final_stats=1` exited 1: `Error: Rust version string does not start with 'rustc'!`. Probes `rustc +nightly --version` and `rustc +nightly-2025-05-01 --version` both exited 1: `Missing manifest in toolchain ...`; no fuzz iterations/crash count can be claimed. |
| `.boru-invite` format and file-open/drop validation | BLOCKED (runtime) | Shared parser and Tauri staging tests pass, but no OS file-open or window-drop event was exercised on DEBSRV. |
| Protocol signature/admission verification and selected identity | BLOCKED (runtime) | Validator unit tests cover valid managed2 and wrong identity; full integrated confirmation flow with a real selected identity was not exercised. |
| Explicit confirmation; rejection/cancellation has no join or membership side effects | BLOCKED | No DEBSRV UI acceptance of reject/cancel and no before/after room/member state comparison was run. |
| Legacy/unsigned invitations rejected over URI and file-open | BLOCKED (runtime) | Existing core tests cover rejection payloads; no complete URI plus actual file-open path test was run. |
| Invitation secrets/full tickets absent from logs | BLOCKED (runtime) | Code review/unit DTO verifies metadata-only staged payload; no integrated runtime log capture/audit was run. |
| Existing CLI behavior documented and usable | PASS (preservation only) | Integration leaves canonical Iced CLI `open`/`join` parsing unchanged. No separate CLI invocation/round-trip acceptance was run on DEBSRV. |
| Overall BRT-057 acceptance | BLOCKED / NOT ACCEPTED | Multiple mandatory runtime and fuzz checks remain unrun; therefore no acceptance pass is claimed. |

## Commands run in this task

- `git status --short --branch && git rev-parse HEAD && git log -1 --oneline` — clean task branch `wt/t_d69d3ede`, HEAD `2f66b8220fdb771523bfe4b15b63ba30cebec729`.
- `git diff --check HEAD^ HEAD && git ls-files fuzz` — exit 0; invitation fuzz target is tracked at `fuzz/fuzz_targets/invitation_ingress.rs`.
- `cargo test --lib --features net invitation_ingress --no-fail-fast` — local attempt timed out at the tool's 420-second limit; no completion/test count produced. This does not supersede the recorded DEBSRV run above (4 passed).
- `cargo fuzz --version` — unavailable locally (`no such command: fuzz`); the prior DEBSRV cargo-fuzz attempt and unusable nightly probes are recorded above.

- `git status --short --branch && git rev-parse --short HEAD` — task branch `wt/t_d69d3ede`, initially `a9a1751d6`; ledger was pre-existing untracked work and preserved.
- `git -C /home/dan/iroh-gossip-chat/.worktrees/t_7ca16c8a status --short && git -C ... log --oneline -4` — confirmed sibling audit tree has local source/lock edits; used only the specified committed integration SHA, not its dirty delta.
- `git -C /home/dan/iroh-gossip-chat/.worktrees/t_293c8238 status --short && git -C ... log --oneline -4 && git -C ... diff -- desktop/src/main.tsx` — reviewed finalized verifier commit `87bff45ff` and small correction (clear staged item only after successful invoke); applied that task-scoped UI fix.
- `git merge --no-commit --no-ff 291fb94b88305c8954a9e3ddd63bad05501151d6` — resolved conflicts in `desktop/src-tauri/src/lib.rs` and `src/desktop_runtime.rs` retaining both feature sets and invitation endpoint peer seeding; committed on this task branch.
- `git diff --check` — PASS after resolution.
- `/home/dan/bin/rb test --manifest-path desktop/src-tauri/Cargo.toml --lib` — DEBSRV remote build/test; 44 passed, 0 failed.
- `/home/dan/bin/rb test --lib --features net invitation_ingress --no-fail-fast` — DEBSRV remote core parser tests; 4 passed, 0 failed.
- `/home/dan/bin/rb check --manifest-path desktop/src-tauri/Cargo.toml` — rerun after source commit, before a docs-only final amendment; DEBSRV remote check exit 0 (Iroh deprecation warning only).
- `pnpm test -- invitation-confirmation.test.tsx` — 15 files / 50 tests passed, including 4 invitation confirmation tests (Vitest configuration ran the complete frontend suite).
- `pnpm typecheck` — exit 0.
- `ssh -o BatchMode=yes -o ConnectTimeout=8 debsrv 'hostname; rustup toolchain list; cargo fuzz --version; command -v Xvfb; command -v xdg-open; command -v xdg-mime; command -v dbus-run-session; command -v xdotool; command -v xte; command -v cargo-fuzz'` — host is `debsrv`; `cargo fuzz --version` unavailable (exit 101, `no such command: fuzz`); Xvfb, xdg-open, xdg-mime, dbus-run-session, and xdotool exist; no xte/cargo-fuzz path reported. No desktop process was deployed or injected.
- `cargo install cargo-fuzz --locked --root /home/dan/.hermes/profiles/codex-coder/cache/scratch/brt057-cargo-tools` — exit 0; installed cargo-fuzz 0.13.2 outside the repository.
- `cargo fuzz list` — exit 0; printed no targets.
- `cargo +nightly fuzz run invitation_ingress /home/dan/.hermes/profiles/codex-coder/cache/scratch/brt057-corpus -- -max_total_time=20 -print_final_stats=1` — exit 1: `Error: Rust version string does not start with 'rustc'!`.
- `rustc +nightly --version` and `rustc +nightly-2025-05-01 --version` — each exit 1: `Missing manifest in toolchain`; local nightly toolchain installs are unusable.
- Added `fuzz/fuzz_targets/invitation_ingress.rs`; `rustfmt --edition 2021 src/invitation_ingress.rs fuzz/fuzz_targets/invitation_ingress.rs` and `git diff --check` passed. The fuzz target itself remains uncompiled or exercised.

## Remaining work / disposition

Run the missing native cold/warm URI and file-open/drop event tests, one-action checks, full URI/file adversarial and fuzz suites, actual confirmation/rejection/cancellation room-state comparisons, runtime secret-log capture, and integrated CLI behavior on an executable deployed build. Tooling probes confirm DEBSRV has Xvfb and xdotool, but no running isolated Tauri process or handler was started and no native-event path was attempted in this run. The fuzz target is present but uncompiled; restore/install a working Rust nightly toolchain (or compatible cargo-fuzz setup) before claiming fuzz evidence. Until every mandatory row passes, BRT-057 remains **BLOCKED / NOT ACCEPTED**.
