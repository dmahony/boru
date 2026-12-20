#!/usr/bin/env bash
# Launch two disposable Boru GUI peers under isolated Xvfb sessions.
set -euo pipefail
[[ "${BORU_FRIEND_E2E_ENABLED:-}" == 1 ]] || {
  echo 'live execution is disabled; use the driver opt-in after downstream authorization' >&2
  exit 2
}
BORU_BIN="${1:?usage: friend_lifecycle_two_peer.sh BORU_BIN ROOT RUN_ID ARTIFACT_DIR}"
ROOT_ARG="${2:?missing private runtime root}"
RUN_ID="${3:?missing run id}"
ARTIFACT_DIR="${4:?missing external artifact directory}"

[[ -x "$BORU_BIN" ]] || { echo 'Boru binary missing or not executable' >&2; exit 2; }
[[ "$RUN_ID" =~ ^friend-e2e-[a-f0-9]{32}$ ]] || { echo 'invalid run id' >&2; exit 2; }
for tool in realpath stat python3 setsid xvfb-run ss ps; do
  command -v "$tool" >/dev/null || { echo "required tool missing: $tool" >&2; exit 2; }
done
ROOT="$(realpath -e -- "$ROOT_ARG")"
TMP_PARENT="$(realpath -e -- "${TMPDIR:-/tmp}")"
[[ "$ROOT" == "$ROOT_ARG" && "$(dirname "$ROOT")" == "$TMP_PARENT" ]] || {
  echo 'runtime root is not the unique direct child of the configured scratch directory' >&2
  exit 2
}
[[ "$(basename "$ROOT")" == boru-friend-lifecycle-* && ! -L "$ROOT" ]] || {
  echo 'runtime root name or type is not owned by this harness' >&2
  exit 2
}
[[ "$(stat -c '%u' "$ROOT")" == "$(id -u)" ]] || { echo 'runtime root owner mismatch' >&2; exit 2; }
chmod 700 "$ROOT"
mkdir -p "$ARTIFACT_DIR"
chmod 700 "$ARTIFACT_DIR"

PID_A= PID_B= OWNED_FILE="$ROOT/owned.json"
cleanup() {
  local rc=$? pid
  trap - EXIT INT TERM
  for pid in "$PID_A" "$PID_B"; do
    [[ -n "$pid" ]] || continue
    # Each PID was created by this launcher's setsid invocation, so its
    # process group is the exact owned cleanup boundary even if the leader
    # exited and Xvfb remains as a child.
    if kill -0 -- "-$pid" 2>/dev/null; then
      kill -TERM -- "-$pid" 2>/dev/null || true
    fi
  done
  for pid in "$PID_A" "$PID_B"; do
    [[ -n "$pid" ]] || continue
    for _ in {1..80}; do
      kill -0 -- "-$pid" 2>/dev/null || break
      sleep .1
    done
    if kill -0 -- "-$pid" 2>/dev/null; then
      kill -KILL -- "-$pid" 2>/dev/null || true
    fi
    wait "$pid" 2>/dev/null || true
  done
  if ! python3 - "$ROOT" "$ARTIFACT_DIR" <<'PY'
import os, pathlib, re, shutil, sys
root, destination = map(pathlib.Path, sys.argv[1:])
logs_root = destination / "logs"
logs_root.mkdir(mode=0o700, parents=True, exist_ok=True)
request_id = re.compile(r"(?i)\b[0-9a-f]{8}:[0-9a-f]{8}:[0-9a-f]+\b")
hex_id = re.compile(r"(?i)(?:0x)?[0-9a-f]{8,64}")
max_log_bytes = 64 * 1024 * 1024
for source in root.rglob("*"):
    if source.is_symlink() or not source.is_file() or not (source.name.endswith(".log") or ".log." in source.name):
        continue
    relative = source.relative_to(root)
    target = logs_root / relative
    target.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    try:
        if source.stat().st_size > max_log_bytes:
            raise OSError("run log exceeded the bounded evidence size")
        text = source.read_text(encoding="utf-8", errors="replace")
        text = request_id.sub("[REDACTED_REQUEST]", text)
        text = hex_id.sub("[REDACTED_ID]", text)
        target.write_text(text, encoding="utf-8")
        os.chmod(target, 0o600)
    except OSError as exc:
        print(f"failed to preserve redacted log: {exc}", file=sys.stderr)
        raise
PY
  then
    echo 'failed to redact/copy run logs' >&2
    rc=1
  fi
  rm -rf -- "$ROOT"
  exit "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

mkdir -p "$ROOT/logs" "$ROOT/peer-a" "$ROOT/peer-b"
chmod 700 "$ROOT" "$ROOT/logs" "$ROOT/peer-a" "$ROOT/peer-b"

# Reserve distinct endpoint UDP and loopback MCP TCP ports together, then
# release them and fail closed if another process wins the small bind window.
read -r UDP_A UDP_B MCP_A MCP_B < <(python3 - <<'PY'
import socket
reserved = []
ports = set()
try:
    for kind, host in ((socket.SOCK_DGRAM, "0.0.0.0"), (socket.SOCK_DGRAM, "0.0.0.0"),
                       (socket.SOCK_STREAM, "127.0.0.1"), (socket.SOCK_STREAM, "127.0.0.1")):
        sock = socket.socket(socket.AF_INET, kind)
        sock.bind((host, 0))
        port = sock.getsockname()[1]
        if port in ports:
            raise SystemExit("port allocator returned a duplicate")
        ports.add(port)
        reserved.append(sock)
    print(*[sock.getsockname()[1] for sock in reserved])
finally:
    for sock in reserved:
        sock.close()
PY
)
python3 - "$UDP_A" "$UDP_B" "$MCP_A" "$MCP_B" <<'PY'
import socket, sys
ports = list(map(int, sys.argv[1:]))
for index, port in enumerate(ports):
    kind = socket.SOCK_DGRAM if index < 2 else socket.SOCK_STREAM
    host = "0.0.0.0" if index < 2 else "127.0.0.1"
    sock = socket.socket(socket.AF_INET, kind)
    try:
        sock.bind((host, port))
    except OSError as exc:
        raise SystemExit(f"selected port became occupied; refusing launch: {exc}")
    finally:
        sock.close()
PY

start_peer() {
  local peer="$1" bind_port="$2" mcp_port="$3" name="$4"
  local peer_root="$ROOT/$peer"
  mkdir -p "$peer_root/home" "$peer_root/data" "$peer_root/config" \
    "$peer_root/cache" "$peer_root/state" "$peer_root/runtime" "$peer_root/tmp"
  chmod 700 "$peer_root" "$peer_root"/*
  (
    export HOME="$peer_root/home"
    export XDG_DATA_HOME="$peer_root/data-home"
    export XDG_CONFIG_HOME="$peer_root/config"
    export XDG_CACHE_HOME="$peer_root/cache"
    export XDG_STATE_HOME="$peer_root/state"
    export XDG_RUNTIME_DIR="$peer_root/runtime"
    export TMPDIR="$peer_root/tmp"
    mkdir -p "$XDG_DATA_HOME"
    chmod 700 "$XDG_DATA_HOME"
    exec setsid xvfb-run -a -f "$peer_root/xauthority" \
      --server-args='-screen 0 1280x900x24 -nolisten tcp' \
      "$BORU_BIN" \
      --data-dir "$peer_root/data" \
      --name "$name" \
      --bind-port "$bind_port" \
      --no-relay --no-dht \
      --mcp --mcp-bind "127.0.0.1:$mcp_port" \
      --enable-gui-test-actions
  ) >"$ROOT/logs/$peer-console.log" 2>&1 &
  if [[ "$peer" == peer-a ]]; then
    PID_A=$!
  else
    PID_B=$!
  fi
}

start_peer peer-a "$UDP_A" "$MCP_A" "$RUN_ID-a"
start_peer peer-b "$UDP_B" "$MCP_B" "$RUN_ID-b"

python3 - "$ROOT" "$PID_A" "$PID_B" "$MCP_A" "$MCP_B" <<'PY'
import json, os, pathlib, sys, tempfile
root = pathlib.Path(sys.argv[1])
pids = list(map(int, sys.argv[2:4]))
ports = list(map(int, sys.argv[4:6]))
owned = {
    "root": str(root),
    "peer_a": {"pid": pids[0], "mcp_port": ports[0]},
    "peer_b": {"pid": pids[1], "mcp_port": ports[1]},
}
fd, temporary = tempfile.mkstemp(prefix=".owned-", dir=root)
try:
    with os.fdopen(fd, "w", encoding="utf-8") as output:
        json.dump(owned, output, separators=(",", ":"))
        output.write("\n")
        output.flush()
        os.fsync(output.fileno())
    os.chmod(temporary, 0o600)
    os.replace(temporary, root / "owned.json")
finally:
    if os.path.exists(temporary):
        os.unlink(temporary)
PY

# Verify that listeners belong to these newly created groups and answer the
# actual local MCP readiness request before yielding control to the driver.
python3 - "$PID_A" "$PID_B" "$MCP_A" "$MCP_B" "$UDP_A" "$UDP_B" <<'PY'
import json, os, re, socket, subprocess, sys, time
pids = list(map(int, sys.argv[1:3]))
mcp_ports = list(map(int, sys.argv[3:5]))
udp_ports = list(map(int, sys.argv[5:7]))
def listener_pids(kind, port):
    args = ["ss", "-H", "-p", "-ltn" if kind == "tcp" else "-lun", f"sport = :{port}"]
    output = subprocess.run(args, capture_output=True, text=True, check=True, timeout=3).stdout
    return {int(pid) for line in output.splitlines() for pid in re.findall(r"pid=(\d+)", line)}
def owned_by_group(kind, port, pgid):
    for pid in listener_pids(kind, port):
        try:
            group = int(subprocess.run(["ps", "-o", "pgid=", "-p", str(pid)], capture_output=True, text=True, check=True, timeout=3).stdout.strip())
        except (OSError, ValueError, subprocess.CalledProcessError):
            continue
        if group == pgid:
            return True
    return False
for index, (pid, port) in enumerate(zip(pids, mcp_ports)):
    deadline = time.monotonic() + 90
    while time.monotonic() < deadline:
        try:
            if os.getpgid(pid) != pid:
                raise SystemExit("peer process group ownership changed")
            if owned_by_group("tcp", port, pid):
                break
        except ProcessLookupError:
            raise SystemExit("peer process exited before MCP readiness")
        time.sleep(0.2)
    else:
        raise SystemExit("MCP listener did not become ready in its owned peer group")
    with socket.create_connection(("127.0.0.1", port), timeout=5) as connection:
        connection.sendall(b'{"jsonrpc":"2.0","id":1,"method":"boru_ping","params":{}}\n')
        data = bytearray()
        deadline = time.monotonic() + 5
        while b"\n" not in data:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise SystemExit("MCP ping response timed out")
            connection.settimeout(remaining)
            chunk = connection.recv(4096)
            if not chunk:
                break
            data.extend(chunk)
            if len(data) > 1_048_576:
                raise SystemExit("MCP ping response exceeded the size limit")
    response = json.loads(bytes(data).split(b"\n", 1)[0])
    if response.get("id") != 1 or "error" in response or "result" not in response:
        raise SystemExit("MCP ping failed")
for pid, port in zip(pids, udp_ports):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if owned_by_group("udp", port, pid):
            break
        time.sleep(0.2)
    else:
        raise SystemExit("Boru endpoint UDP listener is not owned by its peer group")
PY

# Emit no node IDs, keys, or profile data in the readiness descriptor.
python3 - "$ROOT" "$PID_A" "$PID_B" "$MCP_A" "$MCP_B" <<'PY'
import json, pathlib, sys
root = pathlib.Path(sys.argv[1])
pid_a, pid_b, mcp_a, mcp_b = map(int, sys.argv[2:])
descriptor = {
    "ready": True,
    "root": str(root),
    "peer_a": {"pid": pid_a, "mcp_port": mcp_a},
    "peer_b": {"pid": pid_b, "mcp_port": mcp_b},
}
print(json.dumps(descriptor, separators=(",", ":")), flush=True)
PY

# The task driver owns termination; an unexpected peer exit aborts the run.
set +e
wait -n "$PID_A" "$PID_B"
rc=$?
set -e
if (( rc == 0 )); then
  echo 'a peer exited before the driver requested cleanup' >&2
else
  echo "a peer exited unexpectedly (status $rc)" >&2
fi
exit 1
