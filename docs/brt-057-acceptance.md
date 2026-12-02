# BRT-057 invitation ingress acceptance record

**Outcome: BLOCKED — not accepted.** The reviewed Tauri invitation ingress is conflict-resolved and committed on task branch `wt/t_d69d3ede`; the integrated source was compiled/tested on DEBSRV through the repository's `rb` remote-build workflow. Required native cold/warm OS delivery, full adversarial/fuzz matrix, runtime side-effect/log acceptance, and end-to-end CLI checks were not run; compile/unit success is not full DEBSRV acceptance.

## Check ledger

| Check | Status | Evidence / limitation |
|---|---|---|
| Conflict-aware integration of reviewed ingress | PASS | Merged reviewed implementation `291fb94b88305c8954a9e3ddd63bad05501151d6` into task branch `wt/t_d69d3ede`; resolved `desktop/src-tauri/src/lib.rs` and `src/desktop_runtime.rs` to retain peer-seeded room join lifecycle and both invitation/runtime IPC handlers. Applied verifier's small frontend fix: remove staged invitation only after successful acceptance, so backend errors remain visible and retryable. |
| DEBSRV Rust Tauri check | PASS | `rb check --manifest-path desktop/src-tauri/Cargo.toml` — exit 0; ran after source sync by `rb` to DEBSRV. Warnings only from upstream Iroh deprecated `send_fairness`. |
| DEBSRV Tauri unit tests | PASS | `rb test --manifest-path desktop/src-tauri/Cargo.toml --lib` — 44 passed, 0 failed. Includes `invitation_staging` shared ingress and safe-metadata/one-shot staged value tests. |
| DEBSRV strict ingress tests | PASS (unit scope) | `rb test --lib --features net invitation_ingress --no-fail-fast` — 4 passed, 0 failed: verified managed2, wrong identity/legacy/unsigned rejection, URI shape/bad encoding, and file format/extension cases. |
| `git diff --check` | PASS | Ran after merge conflict resolution; no whitespace errors. |
| Frontend invitation confirmation tests | PASS | `pnpm test -- invitation-confirmation.test.tsx` — 15 files / 50 tests passed (including 4 invitation confirmation tests). |
| Frontend TypeScript check | PASS | `pnpm typecheck` — exit 0. |
| Cold-start/warm-start OS delivery, one-link/one-action | BLOCKED | No native URI/file event was injected into a running DEBSRV desktop process; source wiring and unit staging are not runtime event evidence. |
| Malformed URI, duplicate/unknown parameters, invalid encoding, oversized/hostile input | BLOCKED (full matrix) | Parser unit tests cover representative malformed shape and encoding; the complete required adversarial matrix was not run end-to-end against the deployed desktop. |
| Fuzz coverage | BLOCKED | No invitation fuzz target/run evidence was found or run. |
| `.boru-invite` format and file-open/drop validation | BLOCKED (runtime) | Shared parser and Tauri staging tests pass, but no OS file-open or window-drop event was exercised on DEBSRV. |
| Protocol signature/admission verification and selected identity | BLOCKED (runtime) | Validator unit tests cover valid managed2 and wrong identity; full integrated confirmation flow with a real selected identity was not exercised. |
| Explicit confirmation; rejection/cancellation has no join or membership side effects | BLOCKED | No DEBSRV UI acceptance of reject/cancel and no before/after room/member state comparison was run. |
| Legacy/unsigned invitations rejected over URI and file-open | BLOCKED (runtime) | Existing core tests cover rejection payloads; no complete URI plus actual file-open path test was run. |
| Invitation secrets/full tickets absent from logs | BLOCKED (runtime) | Code review/unit DTO verifies metadata-only staged payload; no integrated runtime log capture/audit was run. |
| Existing CLI behavior documented and usable | PASS (preservation only) | Integration leaves canonical Iced CLI `open`/`join` parsing unchanged. No separate CLI invocation/round-trip acceptance was run on DEBSRV. |
| Overall BRT-057 acceptance | BLOCKED / NOT ACCEPTED | Multiple mandatory runtime and fuzz checks remain unrun; therefore no acceptance pass is claimed. |

## Commands run in this task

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
- `ssh -o BatchMode=yes -o ConnectTimeout=8 debsrv 'hostname; git -C /home/dan/iroh-gossip-chat status --short --branch; git -C /home/dan/iroh-gossip-chat rev-parse HEAD'` — confirmed DEBSRV canonical checkout remains at unrelated `c4ba3c0412c966f58d6a76a5aaeecbf872fbe70f` with a pre-existing modified `desktop/src-tauri/Cargo.lock`. The `rb` workflow instead rsyncs this exact task worktree into an isolated `/media/4TBA/boru-build/work-*` source slot and runs remote cargo there; it does not overwrite that dirty checkout or lockfile. Thus remote compilation is proven, but deployment/native GUI acceptance is not.

## Remaining work / disposition

Run the missing native cold/warm URI and file-open/drop event tests, one-action checks, full URI/file adversarial and fuzz suites, actual confirmation/rejection/cancellation room-state comparisons, runtime secret-log capture, and integrated CLI behavior on an executable deployed build. Until every mandatory row passes, BRT-057 remains **BLOCKED / NOT ACCEPTED**.
