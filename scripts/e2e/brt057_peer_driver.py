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

def _free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]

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
    try:
        for role in ROLES:
            root = run_root / role
            root.mkdir(mode=0o700)
            env = os.environ.copy()
            for name in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
                value = root / name.lower()
                value.mkdir(mode=0o700)
                env[name] = str(value)
            env["DISPLAY"] = f":{90 + secrets.randbelow(900)}"
            env["BORU_PORT"] = str(_free_port())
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
            state = json.loads(state_path.read_text()) if state_path.exists() else {}
            if not isinstance(state, dict) or any(k.lower() in {"ticket", "secret", "private_key", "payload"} for k in state):
                raise ValueError("state observer must provide a redacted JSON object")
            results[role] = {"pid": proc.pid, "ready": True, "port": int(env["BORU_PORT"]), "state": state}
        return {"run_id": run_root.name, "peers": results}
    finally:
        for proc in reversed(children):
            if proc.poll() is None:
                try:
                    os.killpg(proc.pid, signal.SIGTERM)
                    proc.wait(timeout=5)
                except (ProcessLookupError, subprocess.TimeoutExpired):
                    proc.kill()
                    proc.wait()

if __name__ == "__main__":
    try:
        print(json.dumps(run(), sort_keys=True))
    except Exception as exc:
        # Deliberately omit exception text: it may contain an accidental secret.
        print(json.dumps({"error": type(exc).__name__}), file=__import__("sys").stderr)
        raise SystemExit(1)
