# BRT-054 tunnel verification evidence

Date: 2026-11-27 (AEDT). Worktree branch `wt/t_492d0d5e`, HEAD `d47c7ebfa` at start. Builds ran through `rb` on DEBSRV (`debsrv`); no Boru compilation ran locally. DEBSRV had 167 GB available before builds, well above the 10 GB reclamation threshold.

## Required build checks

Timings are wall-clock values reported by the command where available.

| Command | Result | Evidence |
|---|---|---|
| `export PATH=$HOME/bin:$PATH; rb check --bin boru --features gui` | PASS, 15.10s cargo check (first attempt exited 255 due to SSH session interruption; rerun succeeded) | `Finished dev profile [unoptimized + debuginfo] target(s) in 15.10s`; existing 250 warnings, no errors. |
| `export PATH=$HOME/bin:$PATH; rb check --manifest-path desktop/src-tauri/Cargo.toml` | PASS, 14.08s | `Finished dev profile [unoptimized + debuginfo] target(s) in 14.08s`; one upstream deprecated-method warning. |
| `pnpm -C desktop install --frozen-lockfile` | PASS, 1.2s | Lockfile up to date; installed 341 packages. pnpm warned that esbuild's build script was ignored. |
| `pnpm -C desktop typecheck && pnpm -C desktop test && pnpm -C desktop build` | PASS | Typecheck succeeded; Vitest 8 files / 24 tests passed in 3.91s; Vite production build transformed 117 modules and completed in 1.48s. |

## Two-peer scenarios

The requested two-peer runtime was not reachable from this runner. Both configured LAN VMs failed SSH with `No route to host`:

```text
ssh -o BatchMode=yes -o ConnectTimeout=5 172.16.0.54 'hostname'
ssh: connect to host 172.16.0.54 port 22: No route to host
ssh -o BatchMode=yes -o ConnectTimeout=5 172.16.0.55 'hostname'
ssh: connect to host 172.16.0.55 port 22: No route to host
```

No runtime attempt is represented as passing. The tunnel testbed/UI does not provide a valid substitute for two real peers.

| Scenario | Result | Reason |
|---|---|---|
| 1. Scan service, trusted offer, B accepts, connected | NOT RUN | Both test peers unreachable (network routing failure). |
| 2. Transfer payload and compare received bytes | NOT RUN | Depends on scenario 1 and reachable peer B. |
| 3. Close from each end; both cleanly disconnected | NOT RUN | Depends on established two-peer tunnel. |
| 4. Revoke while connected; B sees revocation and traffic rejected | NOT RUN | Depends on established two-peer tunnel. |
| 5. Untrusted peer acceptance/connect rejected, no tunnel | NOT RUN | Requires runtime peers; authorization behavior not exercised here. |

## Follow-up

Run all five runtime scenarios on a runner with both tunnel peers reachable and capture peer logs/state transitions and an end-to-end payload checksum. This is an environment gap, not evidence that tunnel behavior passes or fails. Build, Tauri check, desktop typecheck/tests/build all passed; no code workaround was applied.
