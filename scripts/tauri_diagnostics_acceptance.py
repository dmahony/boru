#!/usr/bin/env python3
"""Real-process Tauri diagnostics acceptance driver.

Launches the opt-in (`diagnostics-test`) Tauri desktop executable as a real
application process under `tauri-driver` + WebKitWebDriver with an isolated
profile and a fresh per-process `BORU_TEST_DIAGNOSTICS_TOKEN`, then exercises
the authenticated local IPC seam:

  * wrong / empty / missing token rejection,
  * production `create_identity` (starts the runtime in the temp profile),
  * authenticated readiness (`test_diagnostics_ping`),
  * authenticated snapshot + event cursor (`test_diagnostics_snapshot`),
  * bounded event replay (`test_diagnostics_replay_ui_events`) including
    out-of-range limit rejection.

Two separate processes with distinct isolated profiles are exercised to prove
independent identity/snapshot state. Every wait is bounded and every child
process/profile is cleaned up. Evidence is written as JSON to `BORU_EVIDENCE`
(or `--evidence`).

Environment:
  BORU_TAURI_BIN   path to boru-desktop built with `--features diagnostics-test`
  BORU_EVIDENCE    optional path for the JSON evidence record
  TAURI_DRIVER     optional tauri-driver binary path (default: tauri-driver)
"""

from __future__ import annotations

import json
import os
import secrets
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

DEADLINE_SECONDS = 90
POLL_INTERVAL = 0.25


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def free_display() -> int:
    for n in range(240, 400):
        if not Path(f"/tmp/.X11-unix/X{n}").exists():
            return n
    raise RuntimeError("no free X display found")


def wait_until(what: str, deadline: float, probe):
    last_error = None
    while time.monotonic() < deadline:
        try:
            value = probe()
            if value is not None:
                return value
        except Exception as exc:  # noqa: BLE001 - probe errors are retried until deadline
            last_error = exc
        time.sleep(POLL_INTERVAL)
    raise TimeoutError(f"timed out waiting for {what}: {last_error}")


def http_json(method: str, url: str, body: dict | None = None, timeout: float = 30.0) -> dict:
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(
        url,
        data=data,
        method=method,
        headers={"Content-Type": "application/json"},
    )
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            payload = response.read()
    except urllib.error.HTTPError as exc:
        payload = exc.read()
        try:
            return json.loads(payload)
        except Exception:
            raise RuntimeError(f"HTTP {exc.code} from {url}: {payload[:400]!r}") from exc
    return json.loads(payload) if payload else {}


class Xvfb:
    def __init__(self) -> None:
        self.display = free_display()
        self.child = subprocess.Popen(
            ["Xvfb", f":{self.display}", "-screen", "0", "1280x900x24", "-nolisten", "tcp"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        socket_path = Path(f"/tmp/.X11-unix/X{self.display}")
        deadline = time.monotonic() + 20
        while not socket_path.exists():
            if time.monotonic() > deadline:
                self.close()
                raise TimeoutError(f"Xvfb :{self.display} did not start")
            if self.child.poll() is not None:
                raise RuntimeError(f"Xvfb :{self.display} exited early")
            time.sleep(0.1)

    def close(self) -> None:
        try:
            os.killpg(self.child.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        try:
            self.child.wait(timeout=5)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(self.child.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            self.child.wait()


class Driver:
    """One tauri-driver instance bound to a loopback port."""

    def __init__(self, display: int, env: dict[str, str], port: int, native_port: int) -> None:
        binary = os.environ.get("TAURI_DRIVER", "tauri-driver")
        if not shutil.which(binary):
            for candidate in ("/usr/local/bin/tauri-driver", str(Path.home() / ".cargo/bin/tauri-driver")):
                if Path(candidate).is_file():
                    binary = candidate
                    break
        child_env = dict(os.environ)
        child_env.update(env)
        child_env["DISPLAY"] = f":{display}"
        child_env.pop("WAYLAND_DISPLAY", None)
        self.port = port
        self.base = f"http://127.0.0.1:{port}"
        self.child = subprocess.Popen(
            [
                binary,
                "--port",
                str(port),
                "--native-port",
                str(native_port),
            ],
            env=child_env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        wait_until(
            f"tauri-driver on {self.base}",
            time.monotonic() + DEADLINE_SECONDS,
            self._probe,
        )

    def _probe(self):
        if self.child.poll() is not None:
            output = self.child.stdout.read().decode(errors="replace") if self.child.stdout else ""
            raise RuntimeError(f"tauri-driver exited early: {output[-800:]}")
        try:
            status = http_json("GET", f"{self.base}/status", timeout=2.0)
            return status.get("value", {})
        except Exception:
            return None

    def new_session(self, application: Path) -> str:
        response = http_json(
            "POST",
            f"{self.base}/session",
            {
                "capabilities": {
                    "alwaysMatch": {
                        "tauri:options": {"application": str(application)},
                    }
                }
            },
            timeout=60.0,
        )
        value = response.get("value") or {}
        session_id = value.get("sessionId")
        if not session_id:
            raise RuntimeError(f"tauri-driver session creation failed: {response}")
        return session_id

    def delete_session(self, session_id: str) -> None:
        try:
            http_json("DELETE", f"{self.base}/session/{session_id}", timeout=15.0)
        except Exception:
            pass

    def execute_async(self, session_id: str, script: str, args: list, timeout: float = 30.0):
        response = http_json(
            "POST",
            f"{self.base}/session/{session_id}/execute/async",
            {"script": script, "args": args},
            timeout=timeout,
        )
        if "value" not in response:
            raise RuntimeError(f"execute/async failed: {response}")
        return response["value"]

    def close(self) -> None:
        try:
            os.killpg(self.child.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        try:
            self.child.wait(timeout=10)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(self.child.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            self.child.wait()


INVOKE_SCRIPT = """
const done = arguments[arguments.length - 1];
const cmd = arguments[0];
const payload = arguments[1];
try {
  window.__TAURI_INTERNALS__.invoke(cmd, payload).then(
    value => done({ok: true, value: value}),
    error => done({
      ok: false,
      error: typeof error === 'string' ? error : ((error && error.message) || JSON.stringify(error))
    })
  );
} catch (err) {
  done({ok: false, error: String(err)});
}
"""


def invoke(driver: Driver, session_id: str, cmd: str, payload: dict):
    return driver.execute_async(session_id, INVOKE_SCRIPT, [cmd, payload])


def run_process_slice(
    driver: Driver,
    application: Path,
    label: str,
    token: str,
    evidence: dict,
) -> dict:
    """Exercise one isolated Tauri application process through real IPC."""
    session_id = driver.new_session(application)
    steps = []
    try:
        def call(cmd: str, payload: dict, expect_ok: bool = True):
            result = invoke(driver, session_id, cmd, payload)
            steps.append(
                {
                    "command": cmd,
                    "ok": result.get("ok"),
                    "value": result.get("value") if expect_ok else result.get("error"),
                }
            )
            if expect_ok and not result.get("ok"):
                raise AssertionError(f"{label}: {cmd} failed: {result}")
            if not expect_ok and result.get("ok"):
                raise AssertionError(f"{label}: {cmd} unexpectedly succeeded: {result}")
            return result

        # Missing/empty/wrong tokens must all be rejected by the command layer.
        call("test_diagnostics_ping", {}, expect_ok=False)
        call("test_diagnostics_ping", {"token": ""}, expect_ok=False)
        call("test_diagnostics_ping", {"token": "wrong-" + token}, expect_ok=False)

        # A fresh profile has no runtime until the production identity command
        # creates one; then readiness must succeed with the real token.
        identity = call("create_identity", {"displayName": None})["value"]
        assert isinstance(identity, str) and len(identity) == 64, identity
        ready = call("test_diagnostics_ping", {"token": token})
        assert ready["value"] == "ok", ready

        snapshot = call("test_diagnostics_snapshot", {"token": token})["value"]
        cursor = snapshot.get("cursor") or {}
        assert isinstance(cursor.get("epoch"), str) and cursor["epoch"], cursor
        assert isinstance(cursor.get("revision"), int), cursor

        # Bounded replay from the snapshot cursor must succeed and reject
        # out-of-range page sizes.
        page = call(
            "test_diagnostics_replay_ui_events",
            {"token": token, "cursor": cursor, "limit": 64},
        )["value"]
        assert page.get("kind") in ("events", "resnapshot"), page
        call(
            "test_diagnostics_replay_ui_events",
            {"token": token, "cursor": cursor, "limit": 0},
            expect_ok=False,
        )
        call(
            "test_diagnostics_replay_ui_events",
            {"token": token, "cursor": cursor, "limit": 257},
            expect_ok=False,
        )

        result = {
            "label": label,
            "identity": identity,
            "cursor": cursor,
            "snapshot_keys": sorted((snapshot.get("snapshot") or {}).keys()),
            "replay": page,
            "steps": steps,
        }
        evidence.setdefault("processes", []).append(result)
        return result
    finally:
        driver.delete_session(session_id)


def main() -> int:
    binary = os.environ.get("BORU_TAURI_BIN")
    if not binary:
        print("BORU_TAURI_BIN must point at boru-desktop built with --features diagnostics-test", file=sys.stderr)
        return 2
    application = Path(binary)
    if not application.is_file():
        print(f"BORU_TAURI_BIN does not exist: {application}", file=sys.stderr)
        return 2

    evidence_path = os.environ.get("BORU_EVIDENCE") or tempfile.gettempdir() + "/tauri-diagnostics-evidence.json"
    evidence: dict = {
        "kind": "tauri real-process authenticated diagnostics acceptance",
        "application": str(application),
        "application_sha256": subprocess.check_output(
            ["sha256sum", str(application)], text=True
        ).split()[0],
        "steps": [],
        "processes": [],
        "result": "INCOMPLETE",
    }

    xvfb = Xvfb()
    driver = None
    profiles: list[tempfile.TemporaryDirectory] = []
    try:
        results = []
        for index, label in enumerate(("tauri-process-a", "tauri-process-b")):
            profile = tempfile.TemporaryDirectory(prefix=f"boru-tauri-{index}-")
            profiles.append(profile)
            root = Path(profile.name)
            for sub in ("xdg-config", "xdg-data", "xdg-cache", "xdg-runtime"):
                (root / sub).mkdir(parents=True, exist_ok=True)
            os.chmod(root / "xdg-runtime", 0o700)
            token = secrets.token_hex(32)  # 256-bit per-process token
            env = {
                "HOME": str(root),
                "BORU_DATA_DIR": str(root / "profile"),
                "XDG_CONFIG_HOME": str(root / "xdg-config"),
                "XDG_DATA_HOME": str(root / "xdg-data"),
                "XDG_CACHE_HOME": str(root / "xdg-cache"),
                "XDG_RUNTIME_DIR": str(root / "xdg-runtime"),
                "BORU_TEST_DIAGNOSTICS_TOKEN": token,
                "RUST_BACKTRACE": "1",
            }
            port = free_port()
            native_port = free_port()
            driver = Driver(xvfb.display, env, port, native_port)
            try:
                result = run_process_slice(driver, application, label, token, evidence)
                result["profile"] = str(root)
                results.append(result)
            finally:
                driver.close()
                driver = None

        identities = {r["identity"] for r in results}
        assert len(identities) == 2, f"two isolated processes must have distinct identities: {identities}"
        evidence["distinct_identities"] = sorted(identities)
        evidence["result"] = "PASS"
        return_code = 0
    except Exception as exc:  # noqa: BLE001 - recorded in evidence
        evidence["error"] = f"{type(exc).__name__}: {exc}"
        return_code = 1
    finally:
        if driver is not None:
            driver.close()
        xvfb.close()
        for profile in profiles:
            shutil.rmtree(profile.name, ignore_errors=True)

    Path(evidence_path).parent.mkdir(parents=True, exist_ok=True)
    Path(evidence_path).write_text(json.dumps(evidence, indent=2))
    print(json.dumps({"result": evidence["result"], "evidence": evidence_path, "error": evidence.get("error")}))
    return return_code


if __name__ == "__main__":
    raise SystemExit(main())
