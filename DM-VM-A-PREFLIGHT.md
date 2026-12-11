# DM repro VM-A low-disk preflight (2026-12-11)

## Evidence and decision

Parent `t_b0aab334` evidence was reviewed. Its VM run emitted a 532,348,928-byte `gossip-debug.log` (about 5.4M `Received` records) despite the operator reporting `BORU_DEBUG=0`. Source `src/gossip_debug.rs` in the exact checkout documents the supported semantics: debug builds enable by default, `BORU_DEBUG=0` force-disables (including debug builds), and the setting is read once per process (`should_log`, lines 141-155). Therefore the prior observation does not establish that the opt-out is unsupported; it establishes that the actual Boru child environment was not proven. A supervisor-launched child can have a different environment than the shell/operator process.

Supported suppression: explicitly set `BORU_DEBUG=0` in the Boru process environment, and before any permitted launch inspect `/proc/<boru-pid>/environ` for `BORU_DEBUG=0`; also verify no debug file growth in the designated isolated log path. Do not launch unless the child-environment check is possible. Source evidence: `source/src/gossip_debug.rs` and `source/src/net/mod.rs:203`.

Exact source: `/home/dan/.hermes/kanban/boards/iroh-gossip-chat/workspaces/t_b0aab334/source`, clean branch `task/dm-restart-t_b0aab334`, SHA `a70ba14b6c326dfcc451552d51afeeebd8378be6`.

Build command completed successfully:

```sh
cargo build --locked --bin boru --features gui,video-playback,terminal --config profile.dev.debug=0
```

This is the dev profile with `debug=0` (no debug info, assertions remain enabled; not `--release`). Artifact `target/debug/boru`: **430,299,400 bytes**, SHA-256 `6e1c675606db6f0e0be2d6020733b5febcd3cb4a35ff6378ae055f978504fc39`. `file` verified x86-64 ELF, dynamically linked, not stripped. Features exactly `gui,video-playback,terminal`.

Fresh read-only VM-A check: `ssh -o BatchMode=yes dan@172.16.0.54 'hostname; df -B1 --output=avail /; df -B1 --output=size /'` returned `lubuntuVM-001`, **760,614,912 free bytes** of 36,805,603,328 total. This is the target's `/` filesystem, not a stale value.

## Capacity gate — FAIL CLOSED; no staging or launch

Use a bounded maximum log budget of **600 MiB = 629,145,600 bytes**, conservatively above the prior 532,348,928-byte log, plus **256 MiB = 268,435,456 bytes** reserved free space after payload and log. Required free capacity is artifact + bounded log + reserve = **1,327,880,456 bytes**. Fresh free space is **760,614,912 bytes**, so shortfall is **567,265,544 bytes**. The VM is not safe to stage/run; no file was copied and no process launched or message sent.

Non-destructive option: use an already-existing isolated VM/runtime with at least **1,327,880,456 bytes free on the destination filesystem** at the time of the check (or a larger existing filesystem mounted for the unique task root); do not resize/provision/delete anything as part of this task. Recheck exact hostname and free bytes immediately before staging. This numeric floor assumes one artifact copy and the stated log cap; if other writes consume space, preflight naturally fails.

## Repeatable fail-closed procedure

Run these checks immediately before staging. The script prints the measured values and exits nonzero before `scp`/launch unless all pass. Set SSH target and destination to a freshly named, isolated run root only after owner-approved runtime selection; no standard profile/data paths. **Do not use existing historical roots.** The present VM-A fails the gate and the script intentionally stops.

```bash
#!/usr/bin/env bash
set -euo pipefail
src=/home/dan/.hermes/kanban/boards/iroh-gossip-chat/workspaces/t_b0aab334/source
sha=a70ba14b6c326dfcc451552d51afeeebd8378be6
vm=dan@172.16.0.54
expected_host=lubuntuVM-001
bin="$src/target/debug/boru"
artifact_sha=6e1c675606db6f0e0be2d6020733b5febcd3cb4a35ff6378ae055f978504fc39
log_budget=629145600
reserve=268435456
expected_size=430299400
need=$((expected_size + log_budget + reserve))

test "$(git -C "$src" rev-parse HEAD)" = "$sha"
test -z "$(git -C "$src" status --porcelain)"
test "$(stat -c %s "$bin")" = "$expected_size"
test "$(sha256sum "$bin" | cut -d' ' -f1)" = "$artifact_sha"
read -r host free < <(ssh -o BatchMode=yes -o ConnectTimeout=5 "$vm" \
  'printf "%s " "$(hostname)"; df -B1 --output=avail / | tail -1')
printf 'VM=%s host=%s free=%s need=%s\n' "$vm" "$host" "$free" "$need"
test "$host" = "$expected_host"
test "$free" -ge "$need" || { echo 'FAIL CLOSED: insufficient space; no staging/launch' >&2; exit 1; }
echo 'Preflight passed. This script deliberately does not stage or launch.'
```

The current result must remain a failure. Only after a separately authorized preflight pass may an operator copy to a unique task-specific root. A launch wrapper must set `BORU_DEBUG=0` directly on the Boru child and prove the actual child environment before proceeding with any test actions. Stop immediately if the child environment cannot be checked, the host/branch/hash/free-space check changes, or the log reaches the cap. No cleanup of profiles, databases, logs, caches, historical roots, or unrelated VM data is authorized.

## Validation

- `cargo build ...` above: exit 0, Finished dev profile (5m48s; existing warnings).
- SHA/size/file inspection: completed above.
- `git status --short` in exact source after build: empty (build output untracked/ignored).
- Fresh VM identity/free-space read succeeded; repeated check differed by 8,192 bytes due to intervening activity; use live check, not either sample as authorization.
- Preflight arithmetic checked: required 1,327,880,456 bytes; fresh sample 760,614,912; short by 567,265,544.
- No staging, app launch, message send, DM acceptance claim, provisioning, or deletion performed.
