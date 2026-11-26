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

## Two-peer scenarios — first run (peer VMs unreachable)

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

The follow-up card `t_738b7f27` executed the five runtime scenarios on the two
reachable peer VMs. See "Two-peer runtime scenarios — executed 2026-11-27"
below; that run supersedes the NOT RUN table above. The build, Tauri check and
desktop typecheck/tests/build results stand unchanged.

## Two-peer runtime scenarios — executed 2026-11-27

### Environment

| Item | Value |
|---|---|
| Peer A (tunnel owner / sharer) | `lubuntuVM-001`, Ubuntu 25.10, x86_64, `172.16.0.54`, endpoint id `102dfa44c7151c0168d1eb422570b3f375b1a2a260d3db11f93b1d33dfb3205a` |
| Peer B (tunnel receiver) | `lubuntuVM-002`, Ubuntu 25.10, x86_64, `172.16.0.55`, endpoint id `b24f1d9104d0f7e9d6d54dc0dba9b15ae3045f3e898fb3d95277b7c347111a3d` |
| Runner | local host, reachable to both VMs over bridge `br0` |
| Source under test | worktree `.worktrees/t_492d0d5e`, branch `wt/t_492d0d5e`, HEAD `8845117b2` (tunnel IPC merge `d47c7ebfa`) |
| Build host | DEBSRV (`rb`), 165 GB free before the harness build |
| Binaries on both VMs | `/tmp/tunnel_e2e`, sha256 `13d25cffa2c0061fb08e049c7832d73a921d7236fe0eac141049a0fcac424a34` (39.4 MB, stripped, x86_64) |

The two VMs were shut off at the start of this run and were started with
`sudo virsh start lubuntuVM-001` / `sudo virsh start lubuntuVM-002`; both
answered ICMP and SSH on `172.16.0.54:22` / `172.16.0.55:22` after ~20 s. This
is why the earlier run saw `No route to host`.

### What the runtime exercised

`src/bin/tunnel_e2e.rs` (evidence harness, untracked, built from the same
crate) runs the production tunnel stack as two separate OS processes on two
separate hosts: iroh `Endpoint` + `BORU_TUNNEL_ALPN` router +
`tunnel::service::TunnelService` + `TunnelProtocol` + `LocalTunnelListener` +
`local_service_scan`. All traffic crossed the real LAN (`172.16.0.54` ↔
`172.16.0.55`); the evidence route classification was `Direct` throughout.

Commands (from the harness transcript):

```sh
# build (DEBSRV, warm slot)
rb build --bin tunnel_e2e --no-default-features --features net,local-service-scan

# distribute (identical hash on both peers)
ssh debsrv 'strip ~/boru-build/work-target-0/debug/tunnel_e2e -o /tmp/tunnel_e2e'
ssh debsrv 'cat /tmp/tunnel_e2e' | ssh dan@172.16.0.54 'cat > /tmp/tunnel_e2e && chmod +x /tmp/tunnel_e2e'
ssh debsrv 'cat /tmp/tunnel_e2e' | ssh dan@172.16.0.55 'cat > /tmp/tunnel_e2e && chmod +x /tmp/tunnel_e2e'

# owner / sharer on A
/tmp/tunnel_e2e owner --client-key b24f1d91…1a3d --secret-key <A>   --out /home/dan/brt054-run/owner.jsonl --control /home/dan/brt054-run/ctl --max-seconds 900
# receiver on B
/tmp/tunnel_e2e client --offer /home/dan/brt054-run/offer1.json --secret-key <B>   --out /home/dan/brt054-run/client.jsonl --control /home/dan/brt054-run/ctl --max-seconds 900
# untrusted third endpoint on B
/tmp/tunnel_e2e intruder --offer /home/dan/brt054-run/offer3.json --out /home/dan/brt054-run/intruder.jsonl
# post-revoke re-dial probe on B
/tmp/tunnel_e2e probe --offer /home/dan/brt054-run/offer2.json --out /home/dan/brt054-run/probe.jsonl
```

The orchestrator was `run_brt054.py` (worktree scratch). It drives the owner
and client through control files (`new-tunnel`, `cancel`, `revoke`, `connect`,
`transfer <hold_ms> <label>`, `status`, `quit`) and polls the JSONL evidence
streams. Full command/response transcript, JSONL event streams and the
orchestrator output are attached to `t_738b7f27`.

### Results

| Scenario | Result | Evidence |
|---|---|---|
| 1. Scan service, trusted offer, B accepts, connected | PASS | `scan` found `tunnel_e2e` on port 44565 (label from process name) among 5 suggestions; B verified the capability (`capability_ok: true`, `not_expired: true`); B bound `127.0.0.1:44395`; A state `Available → Connected`, `active_connections: 1`, route `Direct`. |
| 2. Transfer payload, compare bytes | PASS | 1,048,576 bytes sent, 1,048,576 echoed, `match: true`, sha256 `1d02aa78c4e5cf27e1d227a04430ad1375d9fd760ae1f2f78d5bdae65bb5731f` on both sides, 269 ms wall. A's target service independently recorded `bytes_in=1048576`, `sha256_in=1d02aa78…5731f`. |
| 3. Close from each end; both cleanly disconnected | PASS | From B: `client_close` with `port_refuses: true`, live `tcp_connections: 0`, A returned to `Available` with `active_connections: 0`; reconnect then transferred 1 MiB again (`match: true`, 267 ms). From A: owner `cancel` while a transfer was mid-stream → B got `Connection reset by peer (os error 104)` at 125,568/1,048,576 bytes; a fresh transfer after the close failed with `Broken pipe (os error 32)`, 0 bytes delivered. |
| 4. Revoke while connected; B sees revocation and traffic is rejected | PASS | Tunnel 2 was `Connected` (`active_connections: 1`) when the owner revoked it with termination. Final state `Revoked`, removed from the service (`remaining_tunnels: 1`). In-flight transfer reset at 127,360/1,048,576 bytes; next transfer `Broken pipe`; an independent endpoint re-dialling the revoked offer got `tunnel rejected: UnknownTunnel`. |
| 5. Untrusted peer rejected, no tunnel | PASS | Untrusted endpoint `ceb9da86…79cd` attempted (a) the trusted peer's stolen capability, (b) a self-signed capability naming itself, (c) enrollment without a token: all three rejected with `InvalidCapability`, owner tunnel stayed `Available` with `active_connections: 0`. The legitimate peer then used the same tunnel successfully (1 MiB, `match: true`, 275 ms), proving the rejection was authorization-specific rather than a broken tunnel. |

Representative JSONL evidence (verbatim):

```json
{"event":"scan","target_port":44565,"suggestion_count":5,"found_target":true,"match":{"port":44565,"label":"tunnel_e2e","is_http":false}}
{"event":"offer_verified","sequence":1,"capability_ok":true,"capability_error":null,"not_expired":true}
{"event":"transfer","label":"scenario2-transfer","sent_bytes":1048576,"received_bytes":1048576,"sha256_sent":"1d02aa78…5731f","sha256_received":"1d02aa78…5731f","match":true,"wall_ms":269}
{"event":"client_close","local_addr":"127.0.0.1:44395","port_refuses":true,"live":{"reconnecting":false,"tcp_connections":0}}
{"event":"transfer_failed","label":"scenario3b-midstream","stage":"read","received_bytes":125568,"sent_bytes":1048576,"error":"Connection reset by peer (os error 104)"}
{"event":"transfer_failed","label":"scenario3b-post-close","stage":"write_first","error":"Broken pipe (os error 32)"}
{"event":"owner_revoke","result":"revoked","final_state":{"status":"Revoked","active_connections":1},"remaining_tunnels":1}
{"event":"transfer_failed","label":"scenario4-midstream","stage":"read","received_bytes":127360,"sent_bytes":1048576,"error":"Connection reset by peer (os error 104)"}
{"event":"probe","tunnel_id":"77b0a4e7…9d1","result":"rejected","error":"tunnel rejected: UnknownTunnel"}
{"case":"stolen_capability","result":"rejected","error":"tunnel rejected: InvalidCapability"}
{"case":"self_signed_capability","result":"rejected","error":"tunnel rejected: InvalidCapability"}
{"case":"enroll_without_token","result":"rejected","error":"tunnel enrollment rejected: InvalidCapability"}
{"event":"transfer","label":"connect-4","sent_bytes":1048576,"received_bytes":1048576,"match":true,"wall_ms":275}
```

Owner-side target-service digests (proof the bytes reached the shared service):

```text
conn 3 bytes_in=1048576 sha256_in=1d02aa78c4e5cf27e1d227a04430ad1375d9fd760ae1f2f78d5bdae65bb5731f  (scenario 2)
conn 4 bytes_in=1048576 sha256_in=1d02aa78…5731f  (scenario 3 reconnect)
conn 5 bytes_in=524288  sha256_in=450b190ff813a850dd477ec6908482bfd25b05703ee0b8131383d899368d7510  (half delivered, then A-side close)
conn 7 bytes_in=1048576 sha256_in=1d02aa78…5731f  (scenario 4 pre-revoke)
conn 8 bytes_in=524288  sha256_in=450b190f…7510  (half delivered, then revoke)
conn 9 bytes_in=1048576 sha256_in=1d02aa78…5731f  (legitimate transfer after intruder rejection)
```

### Residual scope limits (not failures)

- The signed `TunnelOffer` was delivered by copying the offer JSON between
  peers, not over the whisper control channel; the whisper `ContactAction::TunnelOffer`
  path is covered by the existing signed-contact unit tests, not by this run.
- The Tauri/React tunnel surfaces were not clicked; this run exercised the
  backend tunnel stack that the desktop IPC wraps, not the GUI. The desktop IPC
  currently exposes create/list/scan/revoke but no accept/connect command, so a
  GUI-driven accept path does not exist yet on the Tauri side.
- The Iced GUI has no tunnel MCP test surface, so the tunnel workflow cannot be
  scripted through the existing GUI-test MCP tools.

### Desktop IPC unit tests (supplementary)

`rb test --manifest-path desktop/src-tauri/Cargo.toml tunnel_ipc_commands -- --nocapture`
(DEBSRV, 2m05s link, 2.73s run) → **2 passed, 1 failed**:
`submit_tunnel_offer_rejects_untrusted_peer` fails at
`desktop/src-tauri/src/tests/tunnel_ipc_commands.rs:50` with
`list tunnels after rejection: "tunnel service unavailable"`. The rejection
assertion itself passes; the failing guard is the follow-up `list_tunnels`
call, and the cause is a fixture gap: `desktop/src-tauri/src/test_fixture.rs:106`
leaves `tunnel_service` as `None` while the runtime `setup()` populates it at
`desktop/src-tauri/src/lib.rs:692`. Filed as follow-up card `t_a0659a53`
(fixture fix, codex-coder). This is a test-fixture defect, not a tunnel
authorization failure — the runtime untrusted-rejection path is proven by
scenario 5 above.

No runtime failure was worked around; nothing in this run required a source
change.
