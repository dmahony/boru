#!/usr/bin/env python3
"""Disposable two-process BRT-057 supervisor. Never logs command arguments or ticket bytes.

Commands are supplied as JSON argv arrays in BORU_BRT057_OWNER_CMD and
BORU_BRT057_RECIPIENT_CMD. Each command receives isolated XDG_* paths and a
unique display/port via environment. The command must signal readiness by
creating $BORU_READY_FILE and may write only redacted JSON to $BORU_STATE_FILE.
"""
from __future__ import annotations
import json
import os
from pathlib import Path
import secrets
import signal
import socket
import subprocess
import tempfile
import time

BASE = Path(os.environ.get("BORU_BRT057_ROOT", "/tmp"))
ROLES = ("owner", "recipient")

def _argv(key: str) -> list[str]:
    raw = os.environ.get(key)
    if not raw:
        raise RuntimeError(f"missing {key}")
    value = json.loads(raw)
    if not isinstance(value, list) or not value or not all(isinstance(x, str) for x in value):
        raise ValueError(f"{key} must be a nonempty JSON argv array")
    return value

def _join_with_ticket_stdin(command: list[str], ticket: str, *, cwd: Path, env: dict[str, str]):
    """Run the real CLI safe join path; never place ticket bytes in args or env."""
    if not command or any(not isinstance(arg, str) for arg in command):
        raise ValueError("join command must be a nonempty argv list")
    if not isinstance(ticket, str) or not ticket or "\n" in ticket or "\r" in ticket:
        raise ValueError("ticket must be one nonempty line")
    if "join" not in command or "--ticket-stdin" not in command:
        raise ValueError("join command must select --ticket-stdin")
    completed = subprocess.run(
        command,
        cwd=cwd,
        env=env,
        input=(ticket + "\n").encode("utf-8"),
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        check=False,
    )
    return completed.returncode


def _free_port(used: set[int] | None = None) -> int:
    """Reserve distinct ephemeral port numbers for peers (released before spawn)."""
    used = used if used is not None else set()
    for _ in range(32):
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        if port not in used:
            used.add(port)
            return port
    raise RuntimeError("could not allocate unique peer port")


def _endpoint_owned(port: int, proc: subprocess.Popen) -> bool:
    """Require successful app MCP read API from the configured endpoint and a live child.

    Linux /proc is used to correlate the listening socket inode to a process in
    the launched process group; on other systems ownership cannot be asserted.
    """
    if proc.poll() is not None or not _owns_listening_socket(port, proc.pid):
        return False
    try:
        status = _json_line_call(port, "boru_get_node_status", timeout=1.0)
        snapshot = _json_line_call(port, "get_app_snapshot", timeout=1.0)
    except (OSError, TimeoutError, ValueError, RuntimeError):
        return False
    return isinstance(status, dict) and isinstance(snapshot, dict)


def _owns_listening_socket(port: int, leader_pid: int) -> bool:
    """Match loopback TCP listener inode to leader or its process-group descendants."""
    proc_root = Path("/proc")
    if not proc_root.is_dir():
        return False
    try:
        group = os.getpgid(leader_pid)
        table = Path("/proc/net/tcp").read_text()
        inodes = set()
        for line in table.splitlines()[1:]:
            fields = line.split()
            if len(fields) > 9 and fields[1].endswith(f":{port:04X}") and fields[3] == "0A":
                inodes.add(fields[9])
        for proc in proc_root.iterdir():
            if not proc.name.isdigit():
                continue
            try:
                if os.getpgid(int(proc.name)) != group:
                    continue
                for fd in (proc / "fd").iterdir():
                    if fd.is_symlink() and fd.resolve().name.startswith("socket:["):
                        inode = fd.resolve().name[8:-1]
                        if inode in inodes:
                            return True
            except (OSError, ProcessLookupError, PermissionError):
                continue
    except (OSError, ProcessLookupError):
        return False
    return False

_FORBIDDEN_STATE_KEYS = {"ticket", "secret", "private_key", "privatekey", "payload", "invitation", "uri", "token", "key"}


def _safe_state(value):
    """Reject secret-shaped fields recursively; do not echo rejected content."""
    if isinstance(value, dict):
        for key, child in value.items():
            normalized = str(key).lower().replace("-", "_")
            if any(part in normalized for part in ("ticket", "secret", "private_key", "payload", "invitation", "uri", "token", "key")):
                raise ValueError("state contains a prohibited field")
            _safe_state(child)
    elif isinstance(value, list):
        for child in value:
            _safe_state(child)
    elif value is None or isinstance(value, (bool, int, float, str)):
        return
    else:
        raise ValueError("state contains a non-JSON value")
    return value


def _read_state(path: Path) -> dict:
    """Read the adapter's allowlisted observation; never include raw data in errors."""
    try:
        state = json.loads(path.read_text(encoding="utf-8"))
    except Exception:
        raise ValueError("state observer output is missing or invalid") from None
    if not isinstance(state, dict):
        raise ValueError("state observer must provide a redacted JSON object")
    _safe_state(state)
    required = {"endpoint_owned", "app_api_ready", "participant_count", "action_count"}
    if not required.issubset(state):
        raise ValueError("state observer is missing required readiness/count fields")
    if state["endpoint_owned"] is not True or state["app_api_ready"] is not True:
        raise ValueError("application endpoint or read API is not ready")
    if any(type(state[k]) is not int or state[k] < 0 for k in ("participant_count", "action_count")):
        raise ValueError("state counts must be nonnegative integers")
    return {k: state[k] for k in sorted(required)}


def _json_line_call(port: int, method: str, params: dict | None = None, timeout: float = 5.0):
    """Call loopback newline-delimited MCP; return only decoded application data."""
    request = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}}
    with socket.create_connection(("127.0.0.1", port), timeout=timeout) as conn:
        conn.settimeout(timeout)
        conn.sendall((json.dumps(request) + chr(10)).encode())
        response = bytearray()
        while not response.endswith(bytes([10])):
            chunk = conn.recv(65536)
            if not chunk:
                break
            response.extend(chunk)
    try:
        decoded = json.loads(response)
    except Exception:
        raise ValueError("application MCP response is invalid") from None
    if not isinstance(decoded, dict) or decoded.get("error") is not None:
        raise RuntimeError("application MCP read failed")
    return decoded.get("result")


def _room_fingerprint(room_id: object) -> str:
    """Create a short, non-reversible correlation label for a target room."""
    import hashlib
    if not isinstance(room_id, str) or not room_id:
        raise ValueError("target room identity is missing")
    return hashlib.sha256(room_id.encode("utf-8")).hexdigest()[:12]


def _participant_count(snapshot: object, target_room_fingerprint: str | None = None) -> int:
    """Extract the live count for one room (or sum only for legacy diagnostics)."""
    if not isinstance(snapshot, dict):
        raise ValueError("application snapshot has invalid shape")
    app = snapshot.get("snapshot")
    rooms = app.get("rooms") if isinstance(app, dict) else None
    if not isinstance(rooms, list):
        raise ValueError("application snapshot has no room list")
    counts = []
    for room in rooms:
        if not isinstance(room, dict):
            continue
        count = room.get("participant_count")
        if count is None:
            continue
        if type(count) is not int or count < 0:
            raise ValueError("application snapshot has invalid participant count")
        room_id = room.get("id")
        if target_room_fingerprint is None:
            counts.append(count)
        elif _room_fingerprint(room_id) == target_room_fingerprint:
            counts.append(count)
    if target_room_fingerprint is not None and len(counts) != 1:
        raise ValueError("target room is missing or ambiguous in application snapshot")
    return sum(counts)


def _snapshot_revision(snapshot: object) -> int:
    """Return the native snapshot event cursor revision (not a UI action count)."""
    cursor = snapshot.get("cursor") if isinstance(snapshot, dict) else None
    revision = cursor.get("revision") if isinstance(cursor, dict) else None
    if type(revision) is not int or revision < 0:
        raise ValueError("application snapshot has invalid event revision")
    return revision


def _read_tauri_snapshot(webdriver, target_room_fingerprint: str) -> dict:
    """Invoke registered read-only Tauri command; retain target-room aggregates."""
    raw = webdriver.execute_async_script(
        "const done=arguments[0];"
        "window.__TAURI_INTERNALS__.invoke('get_app_snapshot')"
        ".then(x=>done(x)).catch(()=>done(null));"
    )
    try:
        return {"participant_count": _participant_count(raw, target_room_fingerprint),
                "event_revision": _snapshot_revision(raw),
                "room_fingerprint": target_room_fingerprint}
    except Exception:
        raise ValueError("application snapshot observer returned invalid state") from None


def _click_accept(webdriver) -> int:
    """Click the real visible Tauri Accept invitation control; return driver actions.

    The count is deliberately local to a successful WebDriver command. It is not
    an application event count and is never derived from the snapshot cursor.
    """
    from selenium.webdriver.common.by import By

    button = webdriver.find_element(By.XPATH, "//button[normalize-space()='Accept invitation']")
    button.click()
    return 1


def _observe_accept_transition(webdriver, target_room_fingerprint: str) -> dict:
    """Observe app state on both sides of one successful native UI click."""
    before = _read_tauri_snapshot(webdriver, target_room_fingerprint)
    actions = _click_accept(webdriver)
    after = _read_tauri_snapshot(webdriver, target_room_fingerprint)
    return {
        "driver_accept_actions": actions,
        "before_participant_count": before["participant_count"],
        "after_participant_count": after["participant_count"],
        "membership_transition": after["participant_count"] > before["participant_count"],
    }


def _stop_process_group(proc: subprocess.Popen, grace_seconds: float = 5.0) -> None:
    """Stop the whole isolated process group, even if its leader has exited."""
    try:
        os.killpg(proc.pid, signal.SIGTERM)
    except ProcessLookupError:
        return
    try:
        proc.wait(timeout=grace_seconds)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        proc.wait(timeout=grace_seconds)


def _wait_ready(path: Path, proc: subprocess.Popen, deadline: float) -> None:
    while time.monotonic() < deadline:
        if path.is_file():
            return
        if proc.poll() is not None:
            raise RuntimeError("peer process exited before readiness")
        time.sleep(.1)
    raise TimeoutError("peer readiness timeout")

def run() -> dict:
    run_root = Path(tempfile.mkdtemp(prefix=f"brt057-{secrets.token_hex(8)}-", dir=BASE))
    run_root.chmod(0o700)
    children: list[subprocess.Popen] = []
    results = {}
    used_ports: set[int] = set()
    used_displays: set[str] = set()
    try:
        for role in ROLES:
            root = run_root / role
            root.mkdir(mode=0o700)
            env = os.environ.copy()
            for name in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
                value = root / name.lower()
                value.mkdir(mode=0o700)
                env[name] = str(value)
            display = f":{90 + secrets.randbelow(900)}"
            while display in used_displays:
                display = f":{90 + secrets.randbelow(900)}"
            used_displays.add(display)
            env["DISPLAY"] = display
            env["BORU_PORT"] = str(_free_port(used_ports))
            env["BORU_READY_FILE"] = str(root / "ready")
            env["BORU_STATE_FILE"] = str(root / "state.json")
            env["BORU_ROLE"] = role
            log = (root / "process.log").open("w", encoding="utf-8")
            proc = subprocess.Popen(_argv(f"BORU_BRT057_{role.upper()}_CMD"), cwd=root, env=env,
                                   stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
                                   start_new_session=True)
            children.append(proc)
            _wait_ready(Path(env["BORU_READY_FILE"]), proc, time.monotonic() + 120)
            state_path = Path(env["BORU_STATE_FILE"])
            state = _read_state(state_path)
            if not _endpoint_owned(int(env["BORU_PORT"]), proc):
                raise RuntimeError("peer endpoint ownership or application read APIs not verified")
            # Never publish process identifiers or connection coordinates.
            # The externally visible run label is a short fingerprint only.
            results[role] = {"ready": True, "state": state}
        return {"run_fingerprint": run_root.name.rsplit("-", 1)[-1][:12], "peers": results}
    finally:
        for proc in reversed(children):
            try:
                _stop_process_group(proc)
            except (ProcessLookupError, subprocess.TimeoutExpired):
                # Cleanup is best-effort for every child; continue stopping peers.
                pass

if __name__ == "__main__":
    try:
        print(json.dumps(run(), sort_keys=True))
    except Exception as exc:
        # Deliberately omit exception text: it may contain an accidental secret.
        print(json.dumps({"error": type(exc).__name__}), file=__import__("sys").stderr)
        raise SystemExit(1)
