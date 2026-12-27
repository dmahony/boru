#!/usr/bin/env bash
# Disposable friend-lifecycle launcher. No database fixtures or relationship seeding.
set -euo pipefail
TAURI_BIN="${1:?usage: friend_lifecycle_two_peer.sh TAURI_BIN PEER_BIN [ARTIFACT_DIR]}"
PEER_BIN="${2:?usage: friend_lifecycle_two_peer.sh TAURI_BIN PEER_BIN [ARTIFACT_DIR]}"
ARTIFACT_DIR="${3:-}"
[[ -x "$TAURI_BIN" && -x "$PEER_BIN" ]] || { echo 'binary missing or not executable' >&2; exit 2; }
RUN_ID="friend-$(date +%s)-$$-${RANDOM}"
ROOT="$(mktemp -d "${TMPDIR:-/tmp}/${RUN_ID}.XXXXXX")"
chmod 700 "$ROOT"
TAURI_PID= PEER_PID= DRIVER_PID=
cleanup() {
  local rc=$?; trap - EXIT INT TERM
  for pid in "$DRIVER_PID" "$PEER_PID" "$TAURI_PID"; do
    [[ -n "$pid" ]] || continue
    # Only signal process groups created by this launcher; verify group leader
    # still exists before signaling, and never fall back to a global name kill.
    if kill -0 "$pid" 2>/dev/null && [[ "$(ps -o pgid= -p "$pid" | tr -d ' ')" == "$pid" ]]; then
      kill -TERM -- "-$pid" 2>/dev/null || true
    fi
  done
  for pid in "$DRIVER_PID" "$PEER_PID" "$TAURI_PID"; do
    [[ -n "$pid" ]] || continue
    for _ in {1..50}; do kill -0 "$pid" 2>/dev/null || break; sleep .1; done
    if kill -0 "$pid" 2>/dev/null && [[ "$(ps -o pgid= -p "$pid" | tr -d ' ')" == "$pid" ]]; then kill -KILL -- "-$pid" 2>/dev/null || true; fi
    wait "$pid" 2>/dev/null || true
  done
  if [[ -n "$ARTIFACT_DIR" ]]; then mkdir -p "$ARTIFACT_DIR"; cp -a "$ROOT/." "$ARTIFACT_DIR/"; fi
  rm -rf -- "$ROOT"
  exit "$rc"
}
trap cleanup EXIT INT TERM
mkdir -p "$ROOT/tauri/data" "$ROOT/tauri/config" "$ROOT/tauri/runtime" "$ROOT/peer/data"
chmod 700 "$ROOT"/*
# Select ports while holding the sockets, then release immediately before spawn;
# verify each is still unoccupied before any process starts (fail closed).
read -r DRIVER_PORT PEER_PORT < <(python3 - <<'PY'
import socket
ss=[]
for _ in range(2):
 s=socket.socket(); s.bind(('127.0.0.1',0)); ss.append(s)
print(ss[0].getsockname()[1],ss[1].getsockname()[1])
for s in ss:s.close()
PY
)
python3 - "$DRIVER_PORT" "$PEER_PORT" <<'PY'
import socket,sys
for p in map(int,sys.argv[1:]):
 s=socket.socket()
 try:s.bind(('127.0.0.1',p))
 except OSError as e: raise SystemExit(f'occupied port {p}; refusing launch: {e}')
 finally:s.close()
PY
export XDG_DATA_HOME="$ROOT/tauri/data" XDG_CONFIG_HOME="$ROOT/tauri/config" XDG_RUNTIME_DIR="$ROOT/tauri/runtime"
setsid "$TAURI_BIN" >"$ROOT/tauri.log" 2>&1 & TAURI_PID=$!
setsid "$PEER_BIN" --data-dir "$ROOT/peer/data" --mcp --mcp-bind "127.0.0.1:$PEER_PORT" --no-relay --no-dht --keep-running >"$ROOT/peer.log" 2>&1 & PEER_PID=$!
ready() { local deadline=$((SECONDS+60)); while (( SECONDS < deadline )); do kill -0 "$1" 2>/dev/null || return 1; [[ -f "$2" ]] && grep -q "$3" "$2" && return 0; sleep .2; done; return 1; }
ready "$TAURI_PID" "$ROOT/tauri/data/computer.iroh.boru.desktop/boru.db" . || { echo 'Tauri readiness failed' >&2; exit 1; }
ready "$PEER_PID" "$ROOT/peer/data/logs/boru.log" 'MCP diagnostic server listening on' || { echo 'peer readiness failed' >&2; exit 1; }
# Ensure MCP listener belongs to the launched peer (not merely an open port).
python3 - "$PEER_PORT" "$PEER_PID" <<'PY'
import subprocess,sys
port,pid=sys.argv[1:]
out=subprocess.run(['ss','-ltnp'],capture_output=True,text=True,check=True).stdout
rows=[x for x in out.splitlines() if x.rsplit(':',1)[-1].split()[0]==port]
if not rows or not any(f'pid={pid},' in x for x in rows): raise SystemExit(f'MCP port {port} is not owned by peer pid {pid}')
PY
# Surface descriptor for driver and durable cleanup owns the launcher child groups.
python3 - "$RUN_ID" "$DRIVER_PORT" "$PEER_PORT" "$ROOT" "$TAURI_PID" "$PEER_PID" <<'PY'
import json,sys
run,driver,peer,root,tp,pp=sys.argv[1:]
print(json.dumps({'run_id':run,'driver_port':int(driver),'root':root,'tauri':{'pid':int(tp),'node_id':'read-from-live-profile'},'peer':{'pid':int(pp),'port':int(peer)}},separators=(',',':')),flush=True)
PY
# Keep launcher alive until its parent ends it; shell trap handles all exits.
wait "$PEER_PID"
