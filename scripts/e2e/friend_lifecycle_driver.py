#!/usr/bin/env python3
"""Run the bounded disposable two-peer friend-request lifecycle.

Live execution is opt-in and belongs to the downstream lifecycle gate. The
source-only contract tests never launch Boru or create identities.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import selectors
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import uuid
from typing import Any, Callable

MAX_RUN_TIMEOUT_SECONDS = 900
MIN_RUN_TIMEOUT_SECONDS = 60
MAX_RESPONSE_BYTES = 1_048_576
HEX_IDENTIFIER = re.compile(r"(?i)(?:0x)?[0-9a-f]{8,64}")
REQUEST_IDENTIFIER = re.compile(r"(?i)\b[0-9a-f]{8}:[0-9a-f]{8}:[0-9a-f]+\b")
TERMINAL_FAILURES = {"rejected", "queue_full", "timed_out", "failed"}


class DriverError(RuntimeError):
    """A bounded lifecycle check failed; messages must not include identities."""


def redact_text(value: str) -> str:
    """Redact public-key prefixes, public keys, and request IDs from text."""
    value = REQUEST_IDENTIFIER.sub("[REDACTED_REQUEST]", value)
    return HEX_IDENTIFIER.sub("[REDACTED_ID]", value)


def action_state(payload: Any) -> str | None:
    """Read the serialized GuiActionStatus state from the supported MCP result."""
    if not isinstance(payload, dict) or payload.get("found") is not True:
        return None
    status = payload.get("status")
    if not isinstance(status, dict):
        return None
    value = status.get("state")
    return value.lower() if isinstance(value, str) else None


def find_request(
    snapshot: dict[str, Any], direction: str, peer_id: str, expected_status: str
) -> dict[str, Any] | None:
    """Find a request using the real snapshot's peer and status fields."""
    if direction not in {"incoming", "outgoing"}:
        raise ValueError("direction must be incoming or outgoing")
    requests = snapshot.get(f"{direction}_friend_requests", [])
    if not isinstance(requests, list):
        return None
    expected_status = expected_status.casefold()
    for item in requests:
        if not isinstance(item, dict):
            continue
        if item.get("peer_id") != peer_id:
            continue
        status = item.get("status")
        if isinstance(status, str) and status.casefold() == expected_status:
            request_id = item.get("request_id")
            if isinstance(request_id, str) and request_id:
                return item
    return None


def summarize_snapshot(snapshot: dict[str, Any]) -> dict[str, Any]:
    """Return useful read-only evidence without peer or request identifiers."""
    def statuses(key: str) -> list[str]:
        requests = snapshot.get(key, [])
        if not isinstance(requests, list):
            return []
        return sorted(
            item["status"]
            for item in requests
            if isinstance(item, dict) and isinstance(item.get("status"), str)
        )

    return {
        "active_screen": snapshot.get("active_screen"),
        "neighbor_count": snapshot.get("neighbor_count"),
        "friend_count": snapshot.get("friend_count"),
        "incoming_statuses": statuses("incoming_friend_requests"),
        "outgoing_statuses": statuses("outgoing_friend_requests"),
    }


def bounded_timeout(value: int) -> int:
    if not MIN_RUN_TIMEOUT_SECONDS <= value <= MAX_RUN_TIMEOUT_SECONDS:
        raise ValueError(
            f"run timeout must be between {MIN_RUN_TIMEOUT_SECONDS} and "
            f"{MAX_RUN_TIMEOUT_SECONDS} seconds"
        )
    return value


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


class BoruMcp:
    """Small line-delimited JSON-RPC client for one loopback Boru instance."""

    def __init__(self, port: int, deadline: float):
        self.port = port
        self.deadline = deadline
        self.next_id = 1

    def call(self, method: str, params: dict[str, Any] | None = None) -> Any:
        remaining = self.deadline - time.monotonic()
        if remaining <= 0:
            raise DriverError("overall lifecycle deadline expired")
        request_id = self.next_id
        self.next_id += 1
        request = {
            "jsonrpc": "2.0",
            "id": request_id,
            "method": method,
            "params": params or {},
        }
        timeout = min(35.0 if method == "boru_wait_for_peer" else 8.0, remaining)
        try:
            with socket.create_connection(("127.0.0.1", self.port), timeout=timeout) as conn:
                conn.sendall((json.dumps(request, separators=(",", ":")) + "\n").encode())
                response_bytes = bytearray()
                while b"\n" not in response_bytes:
                    remaining = self.deadline - time.monotonic()
                    if remaining <= 0:
                        raise DriverError("overall lifecycle deadline expired")
                    conn.settimeout(min(timeout, remaining))
                    chunk = conn.recv(65536)
                    if not chunk:
                        break
                    response_bytes.extend(chunk)
                    if len(response_bytes) > MAX_RESPONSE_BYTES:
                        raise DriverError(f"MCP method {method} returned an oversized response")
        except (OSError, TimeoutError) as exc:
            raise DriverError(f"MCP method {method} did not respond: {redact_text(str(exc))}") from exc
        if not response_bytes:
            raise DriverError(f"MCP method {method} returned no response")
        try:
            response = json.loads(bytes(response_bytes).split(b"\n", 1)[0])
        except (UnicodeDecodeError, json.JSONDecodeError) as exc:
            raise DriverError(f"MCP method {method} returned invalid JSON") from exc
        if response.get("id") != request_id:
            raise DriverError(f"MCP method {method} returned a mismatched response")
        if "error" in response:
            error = json.dumps(response["error"], ensure_ascii=True)
            raise DriverError(f"MCP method {method} failed: {redact_text(error)}")
        return response.get("result")


class LifecycleRun:
    def __init__(self, evidence_dir: Path, deadline: float):
        self.evidence_dir = evidence_dir
        self.deadline = deadline
        self.timeline: list[dict[str, Any]] = []

    def record(self, step: str, **fields: Any) -> None:
        self.timeline.append({"step": step, **fields})

    def wait_until(
        self,
        predicate: Callable[[], Any],
        label: str,
        timeout: float = 30.0,
        transient_errors: tuple[type[BaseException], ...] = (),
    ) -> Any:
        local_deadline = min(self.deadline, time.monotonic() + timeout)
        last_error: BaseException | None = None
        while time.monotonic() < local_deadline:
            try:
                result = predicate()
                if result:
                    return result
            except transient_errors as exc:
                last_error = exc
            time.sleep(min(0.2, max(0.0, local_deadline - time.monotonic())))
        if last_error is not None:
            raise DriverError(f"timed out waiting for {label}: {redact_text(str(last_error))}")
        raise DriverError(f"timed out waiting for {label}")

    def snapshot(self, client: BoruMcp) -> dict[str, Any]:
        value = client.call("boru_get_gui_snapshot")
        if not isinstance(value, dict):
            raise DriverError("GUI snapshot is unavailable")
        return value

    def wait_action(self, client: BoruMcp, action_id: str, label: str) -> None:
        def get_state() -> bool:
            value = client.call("boru_gui_get_action_status", {"action_id": action_id})
            state = action_state(value)
            if state in TERMINAL_FAILURES:
                status = value.get("status", {}) if isinstance(value, dict) else {}
                detail = status.get("error") if isinstance(status, dict) else None
                if isinstance(detail, dict):
                    detail = detail.get("message") or detail.get("code")
                raise DriverError(f"GUI action {label} failed: {redact_text(str(detail or state))}")
            return state == "completed"

        self.wait_until(get_state, f"GUI action {label}", timeout=30.0)

    def action(self, client: BoruMcp, command: dict[str, Any], label: str) -> None:
        idempotency_key = "friend_e2e_" + uuid.uuid4().hex
        result = client.call(
            "boru_send_gui_action",
            {"command": command, "idempotency_key": idempotency_key},
        )
        if not isinstance(result, dict) or result.get("sent") is not True:
            raise DriverError(f"GUI action {label} was not queued")
        returned_key = result.get("idempotency_key")
        if not isinstance(returned_key, str) or returned_key != idempotency_key:
            raise DriverError(f"GUI action {label} returned an unexpected action key")
        self.wait_action(client, idempotency_key, label)
        self.record("action_completed", action=label)

    def open_friends(self, client: BoruMcp, label: str) -> None:
        self.action(client, {"command": "open_friends"}, f"open friends on {label}")
        if self.snapshot(client).get("active_screen") != "FriendRequests":
            raise DriverError(f"friend requests screen did not open on {label}")

    def wait_request(
        self,
        client: BoruMcp,
        direction: str,
        peer_id: str,
        status: str,
        label: str,
    ) -> dict[str, Any]:
        return self.wait_until(
            lambda: find_request(self.snapshot(client), direction, peer_id, status),
            label,
            timeout=60.0,
            transient_errors=(DriverError, OSError, TimeoutError),
        )

    def run(self, client_a: BoruMcp, client_b: BoruMcp) -> None:
        status_a = client_a.call("boru_get_node_status")
        status_b = client_b.call("boru_get_node_status")
        peer_a = status_a.get("node_id") if isinstance(status_a, dict) else None
        peer_b = status_b.get("node_id") if isinstance(status_b, dict) else None
        if not isinstance(peer_a, str) or not isinstance(peer_b, str) or not peer_a or not peer_b:
            raise DriverError("fresh peer identities were unavailable")
        if peer_a == peer_b:
            raise DriverError("the two disposable peers reused the same identity")
        self.record("identities", distinct=True, fresh_peer_count=2)

        wait_ms = min(30_000, max(1, int((self.deadline - time.monotonic()) * 1000)))
        discovered_a = client_a.call(
            "boru_wait_for_peer",
            {"peer_id": peer_b, "target_state": "discovered", "timeout_ms": wait_ms},
        )
        if not isinstance(discovered_a, dict) or discovered_a.get("reached") is not True:
            raise DriverError("peer A did not discover peer B")
        wait_ms = min(30_000, max(1, int((self.deadline - time.monotonic()) * 1000)))
        discovered_b = client_b.call(
            "boru_wait_for_peer",
            {"peer_id": peer_a, "target_state": "discovered", "timeout_ms": wait_ms},
        )
        if not isinstance(discovered_b, dict) or discovered_b.get("reached") is not True:
            raise DriverError("peer B did not discover peer A")
        self.record("discovery", peer_a_saw_peer_b=True, peer_b_saw_peer_a=True)

        # Decline first so the same two fresh identities can exercise both
        # terminal paths without seeding a relationship or creating a third peer.
        self.open_friends(client_b, "B")
        self.action(
            client_b,
            {"command": "send_friend_request", "peer_id": peer_a},
            "send request B to A",
        )
        self.open_friends(client_a, "A")
        incoming_decline = self.wait_request(
            client_a, "incoming", peer_b, "pending", "genuine incoming request on A"
        )
        request_id = incoming_decline["request_id"]
        self.action(
            client_a,
            {"command": "decline_friend_request", "request_id": request_id},
            "decline request on A",
        )
        self.wait_request(
            client_a, "incoming", peer_b, "declined", "declined request persisted on A"
        )
        self.record("decline_received", peer="A", incoming_status="Declined")
        self.wait_request(
            client_b, "outgoing", peer_a, "declined", "decline delivered to B"
        )
        self.record("decline_delivered", peer="B", outgoing_status="Declined")
        self.record("decline", incoming_status="Declined", outgoing_status="Declined")

        self.open_friends(client_a, "A")
        self.action(
            client_a,
            {"command": "send_friend_request", "peer_id": peer_b},
            "send request A to B",
        )
        self.open_friends(client_b, "B")
        incoming_accept = self.wait_request(
            client_b, "incoming", peer_a, "pending", "genuine incoming request on B"
        )
        request_id = incoming_accept["request_id"]
        self.action(
            client_b,
            {"command": "accept_friend_request", "request_id": request_id},
            "accept request on B",
        )
        self.wait_request(
            client_b, "incoming", peer_a, "accepted", "accepted request persisted on B"
        )
        self.record("accept_received", peer="B", incoming_status="Accepted")
        self.wait_request(
            client_a, "outgoing", peer_b, "accepted", "acceptance delivered to A"
        )
        self.record("accept_delivered", peer="A", outgoing_status="Accepted")
        self.record("accept", incoming_status="Accepted", outgoing_status="Accepted")

        snapshot_a = self.snapshot(client_a)
        snapshot_b = self.snapshot(client_b)
        self.record("final_state", peer_a=summarize_snapshot(snapshot_a), peer_b=summarize_snapshot(snapshot_b))


def read_line_with_deadline(proc: subprocess.Popen[bytes], timeout: float) -> bytes:
    if proc.stdout is None:
        raise DriverError("launcher stdout is unavailable")
    selector = selectors.DefaultSelector()
    selector.register(proc.stdout, selectors.EVENT_READ)
    data = bytearray()
    end = time.monotonic() + timeout
    try:
        while time.monotonic() < end:
            if proc.poll() is not None and not data:
                raise DriverError("launcher exited before reporting readiness")
            events = selector.select(min(0.5, max(0.0, end - time.monotonic())))
            if not events:
                continue
            chunk = os.read(proc.stdout.fileno(), 4096)
            if not chunk:
                raise DriverError("launcher closed readiness output")
            data.extend(chunk)
            if len(data) > 16_384:
                raise DriverError("launcher readiness descriptor is oversized")
            if b"\n" in data:
                return bytes(data).split(b"\n", 1)[0]
        raise DriverError("launcher readiness timed out")
    finally:
        selector.close()


def proc_identity(pid: int) -> tuple[int, int] | None:
    """Return (process-group ID, start ticks) for an existing process."""
    try:
        text = Path(f"/proc/{pid}/stat").read_text(encoding="ascii")
        fields = text[text.rfind(")") + 2 :].split()
        return int(fields[2]), int(fields[19])
    except (OSError, ValueError, IndexError):
        return None


def group_has_owned_process(pgid: int, group_start_ticks: int) -> bool:
    """Confirm a live process still belongs to this exact run-owned group."""
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        identity = proc_identity(int(entry.name))
        if identity and identity[0] == pgid and identity[1] >= group_start_ticks:
            return True
    return False


def stop_owned_group(pgid: int, group_start_ticks: int) -> bool:
    if not group_has_owned_process(pgid, group_start_ticks):
        return True
    try:
        os.killpg(pgid, signal.SIGTERM)
    except ProcessLookupError:
        return True
    deadline = time.monotonic() + 5.0
    while time.monotonic() < deadline:
        if not group_has_owned_process(pgid, group_start_ticks):
            return True
        time.sleep(0.1)
    if group_has_owned_process(pgid, group_start_ticks):
        try:
            os.killpg(pgid, signal.SIGKILL)
        except ProcessLookupError:
            return True
    deadline = time.monotonic() + 2.0
    while time.monotonic() < deadline:
        if not group_has_owned_process(pgid, group_start_ticks):
            return True
        time.sleep(0.1)
    return not group_has_owned_process(pgid, group_start_ticks)


def load_descriptor(raw: bytes, expected_root: Path) -> dict[str, Any]:
    try:
        value = json.loads(raw)
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise DriverError("launcher returned invalid readiness JSON") from exc
    if not isinstance(value, dict) or value.get("ready") is not True:
        raise DriverError("launcher readiness descriptor is incomplete")
    if Path(str(value.get("root", ""))).resolve() != expected_root:
        raise DriverError("launcher selected an unexpected private root")
    for key in ("peer_a", "peer_b"):
        peer = value.get(key)
        if not isinstance(peer, dict):
            raise DriverError("launcher omitted a managed peer")
        if not isinstance(peer.get("pid"), int) or not isinstance(peer.get("mcp_port"), int):
            raise DriverError("launcher returned invalid managed-peer metadata")
    return value


def create_private_directory(path: Path) -> None:
    path.mkdir(parents=True, exist_ok=False, mode=0o700)
    os.chmod(path, 0o700)


def validate_external_path(path: Path, repo_root: Path, label: str) -> Path:
    resolved = path.expanduser().resolve()
    if resolved == repo_root or repo_root in resolved.parents:
        raise DriverError(f"{label} must be outside the repository")
    return resolved


def run_live(args: argparse.Namespace) -> int:
    binary = args.boru_bin.expanduser().resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise DriverError("Boru binary is missing or not executable")
    run_timeout = bounded_timeout(args.run_timeout)
    binary_sha256 = sha256_file(binary)
    repo_root = Path(__file__).resolve().parents[2]
    scratch_base = Path(os.environ.get("TMPDIR") or tempfile.gettempdir()).expanduser().resolve()
    if not scratch_base.is_dir():
        raise DriverError("configured scratch directory does not exist")
    scratch_base = validate_external_path(scratch_base, repo_root, "runtime scratch directory")
    artifacts_base = validate_external_path(args.artifacts_dir, repo_root, "artifacts directory")
    artifacts_base.mkdir(parents=True, exist_ok=True, mode=0o700)
    os.chmod(artifacts_base, 0o700)
    run_id = "friend-e2e-" + uuid.uuid4().hex
    evidence_dir = artifacts_base / run_id
    runtime_root = scratch_base / ("boru-friend-lifecycle-" + uuid.uuid4().hex)
    create_private_directory(runtime_root)
    try:
        create_private_directory(evidence_dir)
    except BaseException:
        try:
            shutil.rmtree(runtime_root)
        except OSError as cleanup_error:
            raise DriverError(
                "failed to clean private runtime root after evidence setup failed"
            ) from cleanup_error
        raise

    evidence: dict[str, Any] = {
        "format_version": 1,
        "run_id": run_id,
        "outcome": "running",
        "source_binary_sha256": binary_sha256,
        "live_lifecycle_attempted": False,
        "live_lifecycle_performed": False,
        "steps": [],
        "failure": None,
        "cleanup_complete": False,
    }
    launcher = Path(__file__).with_name("friend_lifecycle_two_peer.sh").resolve()
    command = [str(launcher), str(binary), str(runtime_root), run_id, str(evidence_dir)]
    env = os.environ.copy()
    env["TMPDIR"] = str(scratch_base)
    started = time.monotonic()
    deadline = started + run_timeout
    proc: subprocess.Popen[bytes] | None = None
    descriptor: dict[str, Any] | None = None
    lifecycle: LifecycleRun | None = None
    owned_groups: list[tuple[int, int]] = []

    try:
        if not launcher.is_file() or not os.access(launcher, os.X_OK):
            raise DriverError("friend lifecycle launcher is missing or not executable")
        proc = subprocess.Popen(
            command,
            cwd=runtime_root,
            env=env,
            stdout=subprocess.PIPE,
            stderr=None,
            start_new_session=True,
            bufsize=0,
        )
        raw_descriptor = read_line_with_deadline(proc, min(120.0, max(1.0, deadline - time.monotonic())))
        descriptor = load_descriptor(raw_descriptor, runtime_root)
        for name in ("peer_a", "peer_b"):
            pid = descriptor[name]["pid"]
            identity = proc_identity(pid)
            if identity is None or identity[0] != pid:
                raise DriverError("launcher peer process group is not owned by this run")
            owned_groups.append((pid, identity[1]))
        clients = {
            name: BoruMcp(descriptor[name]["mcp_port"], deadline)
            for name in ("peer_a", "peer_b")
        }
        for name, client in clients.items():
            ping = client.call("boru_ping")
            snapshot = client.call("boru_get_gui_snapshot")
            if not isinstance(snapshot, dict) or snapshot.get("gui_test_actions_enabled") is not True:
                raise DriverError(f"GUI test actions are not enabled on {name}")
            if ping is None:
                raise DriverError(f"MCP readiness failed on {name}")
        evidence["live_lifecycle_attempted"] = True
        lifecycle = LifecycleRun(evidence_dir, deadline)
        lifecycle.run(clients["peer_a"], clients["peer_b"])
        evidence["steps"] = lifecycle.timeline
        clients["peer_a"].call("boru_ping")
        clients["peer_b"].call("boru_ping")
        if proc.poll() is not None:
            raise DriverError("launcher exited before lifecycle verification completed")
        evidence["live_lifecycle_performed"] = True
        evidence["outcome"] = "passed"
    except BaseException as exc:
        evidence["outcome"] = "failed"
        evidence["failure"] = redact_text(str(exc)) or type(exc).__name__
        if lifecycle is not None:
            evidence["steps"] = lifecycle.timeline
        if descriptor is None:
            descriptor_file = runtime_root / "owned.json"
            try:
                descriptor = json.loads(descriptor_file.read_text(encoding="utf-8"))
            except (OSError, json.JSONDecodeError):
                descriptor = None
        if descriptor:
            for name in ("peer_a", "peer_b"):
                peer = descriptor.get(name)
                if isinstance(peer, dict) and isinstance(peer.get("pid"), int):
                    identity = proc_identity(peer["pid"])
                    if identity and identity[0] == peer["pid"]:
                        owned_groups.append((peer["pid"], identity[1]))
    finally:
        cleanup_ok = True
        if proc is not None and proc.poll() is None:
            try:
                proc.send_signal(signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                proc.wait(timeout=35)
            except subprocess.TimeoutExpired:
                parent_identity = proc_identity(proc.pid)
                if parent_identity and parent_identity[0] == proc.pid:
                    stop_owned_group(proc.pid, parent_identity[1])
                try:
                    proc.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    cleanup_ok = False
        for pgid, start_ticks in owned_groups:
            cleanup_ok = stop_owned_group(pgid, start_ticks) and cleanup_ok
        if runtime_root.exists():
            if cleanup_ok and runtime_root.parent == scratch_base and runtime_root.name.startswith("boru-friend-lifecycle-"):
                try:
                    shutil.rmtree(runtime_root)
                except OSError as exc:
                    cleanup_ok = False
                    evidence["failure"] = redact_text(f"private runtime cleanup failed: {exc}")
            else:
                cleanup_ok = False
        evidence["cleanup_complete"] = cleanup_ok
        evidence["duration_seconds"] = round(time.monotonic() - started, 3)
        if not cleanup_ok and evidence.get("outcome") == "passed":
            evidence["outcome"] = "failed"
            evidence["failure"] = "owned process cleanup did not complete"
        result_path = evidence_dir / "result.json"
        temporary_path = evidence_dir / ".result.json.tmp"
        temporary_path.write_text(json.dumps(evidence, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        os.chmod(temporary_path, 0o600)
        os.replace(temporary_path, result_path)
        print(f"outcome={evidence['outcome']} cleanup_complete={cleanup_ok} evidence={result_path}")

    return 0 if evidence["outcome"] == "passed" and evidence["cleanup_complete"] else 1


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--boru-bin", type=Path, required=True)
    parser.add_argument(
        "--artifacts-dir",
        type=Path,
        default=Path.home() / ".hermes" / "cache" / "scratch" / "boru-friend-lifecycle",
    )
    parser.add_argument("--run-timeout", type=int, default=300)
    args = parser.parse_args(argv)
    try:
        bounded_timeout(args.run_timeout)
    except ValueError as exc:
        parser.error(str(exc))
    if os.environ.get("BORU_FRIEND_E2E_ENABLED") != "1":
        parser.error(
            "live execution is disabled; set BORU_FRIEND_E2E_ENABLED=1 only after "
            "the downstream lifecycle gate authorizes the run"
        )
    try:
        return run_live(args)
    except (DriverError, OSError, ValueError) as exc:
        print(f"friend lifecycle failed: {redact_text(str(exc))}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
