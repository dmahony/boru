#!/usr/bin/env python3
"""Opt-in two-peer React/Tauri invitation-and-acceptance verification.

The live path drives two independent WebDriver sessions through the shipped
React controls. It does not call Boru MCP, inject GUI actions, seed SQLite, or
read application stores directly. Decline, block, messaging, and reopen
persistence remain outside this bounded runner.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import traceback
import uuid
from typing import Any, Callable

MIN_RUN_TIMEOUT_SECONDS = 60
MAX_RUN_TIMEOUT_SECONDS = 900
GIT_SHA_LENGTHS = {40, 64}


class DriverError(RuntimeError):
    """A bounded UI assertion failed; messages must not contain peer data."""


def bounded_timeout(value: int) -> int:
    if not MIN_RUN_TIMEOUT_SECONDS <= value <= MAX_RUN_TIMEOUT_SECONDS:
        raise ValueError(
            f"run timeout must be between {MIN_RUN_TIMEOUT_SECONDS} and "
            f"{MAX_RUN_TIMEOUT_SECONDS} seconds"
        )
    return value


def relationship_state(text: str) -> str | None:
    prefix = "Relationship:"
    for line in text.splitlines():
        if line.strip().startswith(prefix):
            return line.strip()[len(prefix):].strip().casefold()
    return None


def invitation_delivery_state(text: str) -> str | None:
    normalized = text.casefold()
    if "invitation saved and sent to " in normalized:
        return "sent"
    if "transport delivery failed" in normalized:
        return "failed"
    return None


def acceptance_delivery_state(text: str) -> str | None:
    normalized = text.casefold()
    if "friend request accepted and sent to " in normalized:
        return "sent"
    if "confirmation delivery failed" in normalized:
        return "failed"
    return None


def validate_sha(value: str, label: str) -> str:
    normalized = value.strip().lower()
    if len(normalized) not in GIT_SHA_LENGTHS or any(c not in "0123456789abcdef" for c in normalized):
        raise DriverError(f"{label} must be a full 40- or 64-character lowercase hex digest")
    return normalized


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def verify_source_provenance(repo_root: Path, binary: Path, remote_head: str, remote_binary_sha256: str) -> tuple[str, str]:
    remote_head = validate_sha(remote_head, "verified remote git rev-parse HEAD")
    remote_binary_sha256 = validate_sha(remote_binary_sha256, "verified remote binary SHA-256")
    if len(remote_binary_sha256) != 64:
        raise DriverError("verified remote binary SHA-256 must be 64 hex characters")
    try:
        local_head = subprocess.run(
            ["git", "-C", str(repo_root), "rev-parse", "HEAD"],
            check=True,
            capture_output=True,
            text=True,
            timeout=10,
        ).stdout.strip().lower()
        dirty = subprocess.run(
            ["git", "-C", str(repo_root), "status", "--porcelain"],
            check=True,
            capture_output=True,
            text=True,
            timeout=10,
        ).stdout.strip()
    except (OSError, subprocess.SubprocessError) as exc:
        raise DriverError("could not verify the task worktree revision") from exc
    if local_head != remote_head:
        raise DriverError("remote and task-worktree source revisions differ")
    if dirty:
        raise DriverError("task worktree is not clean; commit or discard task-owned changes first")
    local_binary_sha256 = sha256_file(binary)
    if local_binary_sha256 != remote_binary_sha256:
        raise DriverError("local and remote Boru binary SHA-256 values differ")
    return local_head, local_binary_sha256


def validate_external_path(path: Path, repo_root: Path, label: str) -> Path:
    resolved = path.expanduser().resolve()
    if resolved == repo_root or repo_root in resolved.parents:
        raise DriverError(f"{label} must be outside the repository")
    return resolved


def create_private_directory(path: Path) -> None:
    path.mkdir(parents=True, exist_ok=False, mode=0o700)
    os.chmod(path, 0o700)


def port_is_free(port: int) -> bool:
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as listener:
            listener.bind(("127.0.0.1", port))
        return True
    except OSError:
        return False


def listener_pids(port: int) -> set[int]:
    ss = shutil.which("ss")
    if ss is None:
        raise DriverError("ss is required to verify WebDriver port ownership")
    try:
        output = subprocess.run(
            [ss, "-ltnp", f"sport = :{port}"],
            check=True,
            capture_output=True,
            text=True,
            timeout=5,
        ).stdout
    except (OSError, subprocess.SubprocessError) as exc:
        raise DriverError("could not inspect WebDriver listener ownership") from exc
    return {int(pid) for pid in re.findall(r"\bpid=(\d+)\b", output)}


def wait_until(predicate: Callable[[], Any], label: str, deadline: float, timeout: float = 30.0) -> Any:
    local_deadline = min(deadline, time.monotonic() + timeout)
    while time.monotonic() < local_deadline:
        try:
            value = predicate()
            if value:
                return value
        except Exception:
            pass
        time.sleep(0.2)
    raise DriverError(f"timed out waiting for {label}")


def process_identity(pid: int) -> tuple[int, int] | None:
    """Return process-group ID and kernel start ticks for an owned process."""
    try:
        text = Path(f"/proc/{pid}/stat").read_text(encoding="ascii")
        fields = text[text.rfind(")") + 2:].split()
        return int(fields[2]), int(fields[19])
    except (OSError, ValueError, IndexError):
        return None


def group_has_owned_process(pgid: int, group_start_ticks: int) -> bool:
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        identity = process_identity(int(entry.name))
        if identity and identity[0] == pgid and identity[1] >= group_start_ticks:
            return True
    return False


def group_wait(pgid: int, group_start_ticks: int, timeout: float) -> bool:
    local_deadline = time.monotonic() + timeout
    while time.monotonic() < local_deadline:
        if not group_has_owned_process(pgid, group_start_ticks):
            return True
        time.sleep(0.1)
    return not group_has_owned_process(pgid, group_start_ticks)


class ReactLifecycleRun:
    def __init__(self, binary: Path, runtime_root: Path, deadline: float):
        self.binary = binary
        self.runtime_root = runtime_root
        self.deadline = deadline
        self.sessions: list[dict[str, Any]] = []
        self.steps: list[dict[str, Any]] = []
        try:
            from selenium import webdriver
            from selenium.webdriver.chrome.options import Options
            from selenium.webdriver.common.by import By
        except ImportError as exc:
            raise DriverError("Selenium is required on the Linux WebDriver host") from exc
        self.webdriver = webdriver
        self.Options = Options
        self.By = By

    def record(self, step: str, passed: bool = True) -> None:
        self.steps.append({"step": step, "passed": passed})

    def _button(self, web: Any, name: str, *, prefix: bool = False) -> Any:
        for button in web.find_elements(self.By.TAG_NAME, "button"):
            label = button.text.strip()
            if (label.startswith(name) if prefix else label == name) and button.is_enabled():
                return button
        return False

    def click_button(self, web: Any, name: str, *, prefix: bool = False) -> None:
        button = wait_until(
            lambda: self._button(web, name, prefix=prefix),
            f"React button {name}",
            self.deadline,
        )
        button.click()

    def _start_peer(self, label: str, port: int) -> Any:
        profile = self.runtime_root / label.lower()
        for directory in ("home", "data", "config", "cache", "state", "runtime", "tmp", "logs"):
            (profile / directory).mkdir(parents=True, exist_ok=True, mode=0o700)
            os.chmod(profile / directory, 0o700)
        env = os.environ.copy()
        env.update({
            "HOME": str(profile / "home"),
            "XDG_DATA_HOME": str(profile / "data"),
            "XDG_CONFIG_HOME": str(profile / "config"),
            "XDG_CACHE_HOME": str(profile / "cache"),
            "XDG_STATE_HOME": str(profile / "state"),
            "XDG_RUNTIME_DIR": str(profile / "runtime"),
            "TMPDIR": str(profile / "tmp"),
            "BORU_DESKTOP_LOG": str(profile / "logs" / "desktop.log"),
        })
        native_driver = shutil.which("WebKitWebDriver") or "/usr/bin/WebKitWebDriver"
        tauri_driver = shutil.which("tauri-driver")
        if not Path(native_driver).is_file() or tauri_driver is None:
            raise DriverError("tauri-driver and WebKitWebDriver are required on the Linux host")
        log = (profile / "logs" / "tauri-driver.log").open("wb")
        try:
            process = subprocess.Popen(
                [tauri_driver, "--native-driver", native_driver, "--port", str(port)],
                cwd=profile,
                env=env,
                stdin=subprocess.DEVNULL,
                stdout=log,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
        finally:
            log.close()
        identity = process_identity(process.pid)
        if identity is None or identity[0] != process.pid:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=3)
            raise DriverError(f"could not establish ownership of {label} tauri-driver process group")
        self.sessions.append({"name": label, "process": process, "pgid": identity[0], "start_ticks": identity[1], "web": None})
        wait_until(
            lambda: process.poll() is None and self._tcp_open(port),
            f"{label} tauri-driver readiness",
            self.deadline,
            timeout=60,
        )
        pids = listener_pids(port)
        if not pids or any(
            (owner := process_identity(pid)) is None
            or owner[0] != identity[0]
            or owner[1] < identity[1]
            for pid in pids
        ):
            raise DriverError(f"{label} WebDriver port is not owned by this run")
        options = self.Options()
        options.set_capability("browserName", "wry")
        options.set_capability("tauri:options", {"application": str(self.binary)})
        options.set_capability("timeouts", {"implicit": 0, "pageLoad": 30000, "script": 30000})
        web = self.webdriver.Remote(command_executor=f"http://127.0.0.1:{port}", options=options)
        self.sessions[-1]["web"] = web
        self.create_identity(web)
        self.record(f"fresh_identity_created_{label.lower()}")
        return web

    @staticmethod
    def _tcp_open(port: int) -> bool:
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                return True
        except OSError:
            return False

    def create_identity(self, web: Any) -> None:
        wait_until(
            lambda: web.find_elements(self.By.XPATH, "//h1[normalize-space()='Welcome to Boru']"),
            "fresh profile onboarding",
            self.deadline,
            timeout=60,
        )
        self.click_button(web, "Create profile")
        self.click_button(web, "Confirm and create")
        wait_until(lambda: self._button(web, "People"), "created profile workspace", self.deadline, timeout=90)

    def own_profile_id(self, web: Any) -> str:
        self.click_button(web, "People")
        self.click_button(web, "My profile")
        element = wait_until(
            lambda: next(iter(web.find_elements(self.By.CSS_SELECTOR, ".profile-card small")), False),
            "own profile identifier in the rendered profile panel",
            self.deadline,
        )
        value = element.text.strip()
        if not value:
            raise DriverError("rendered profile identifier was empty")
        return value

    def create_invitation(self, web: Any) -> str:
        self.click_button(web, "Create invitation")
        field = wait_until(
            lambda: next(iter(web.find_elements(self.By.CSS_SELECTOR, "input[aria-label='Generated peer invitation']")), False),
            "runtime-generated invitation field",
            self.deadline,
        )
        value = field.get_attribute("value") or ""
        if not value.startswith("boru-chat://pair/"):
            raise DriverError("React did not render a Boru peer invitation")
        return value

    def status_text(self, web: Any, marker: str) -> str:
        def find() -> Any:
            for status in web.find_elements(self.By.CSS_SELECTOR, "p[role='status']"):
                if marker.casefold() in status.text.casefold():
                    return status.text
            return False
        return wait_until(find, marker, self.deadline)

    def run(self) -> None:
        ports = (4444, 4445)
        if shutil.which("ss") is None:
            raise DriverError("ss is required to verify WebDriver port ownership")
        if any(not port_is_free(port) for port in ports):
            raise DriverError("WebDriver port 4444 or 4445 is occupied; refusing to attach or launch")
        peer_a = self._start_peer("A", ports[0])
        peer_b = self._start_peer("B", ports[1])

        identity_a = self.own_profile_id(peer_a)
        identity_b = self.own_profile_id(peer_b)
        if identity_a == identity_b:
            raise DriverError("two disposable profiles rendered the same identity")
        self.record("independent_profiles_have_distinct_identities")

        invitation = self.create_invitation(peer_a)
        self.record("react_generated_peer_invitation")
        self.click_button(peer_b, "Friends", prefix=True)
        invitation_field = wait_until(
            lambda: next(iter(peer_b.find_elements(self.By.CSS_SELECTOR, "input[aria-label='Peer invitation']")), False),
            "peer invitation input on B",
            self.deadline,
        )
        invitation_field.clear()
        invitation_field.send_keys(invitation)
        self.click_button(peer_b, "Accept invitation")
        invitation_status = self.status_text(peer_b, "Invitation saved")
        if invitation_delivery_state(invitation_status) != "sent" or identity_a not in invitation_status:
            raise DriverError("B did not report a persisted, delivered invitation request to A")
        self.record("B_submitted_invitation_through_react")

        self.click_button(peer_a, "Refresh")
        incoming_row = wait_until(
            lambda: next(
                (
                    row
                    for row in peer_a.find_elements(self.By.CSS_SELECTOR, "article.peer-row")
                    if identity_b in row.text
                    and any(button.text.strip() == "Accept" for button in row.find_elements(self.By.TAG_NAME, "button"))
                ),
                False,
            ),
            "B's incoming request rendered on A",
            self.deadline,
            timeout=60,
        )
        self.record("A_rendered_incoming_request")
        accept_button = next(button for button in incoming_row.find_elements(self.By.TAG_NAME, "button") if button.text.strip() == "Accept")
        accept_button.click()
        acceptance_status = self.status_text(peer_a, "Friend request accepted")
        if acceptance_delivery_state(acceptance_status) != "sent" or identity_b not in acceptance_status:
            raise DriverError("A did not report a persisted, delivered acceptance control to B")
        wait_until(
            lambda: relationship_state("\n".join(e.text for e in peer_a.find_elements(self.By.CSS_SELECTOR, ".profile-card p"))) == "friends",
            "A's accepted relationship through get_peer_profile",
            self.deadline,
        )
        self.record("A_rendered_accepted_relationship")

        self.click_button(peer_b, "View peer relationship")
        wait_until(lambda: self._button(peer_b, "Refresh relationship"), "B peer profile refresh control", self.deadline)
        def refresh_b_relationship() -> str | None:
            paragraphs = "\n".join(e.text for e in peer_b.find_elements(self.By.CSS_SELECTOR, ".profile-card p"))
            current = relationship_state(paragraphs)
            if current == "friends":
                return current
            self.click_button(peer_b, "Refresh relationship")
            time.sleep(0.25)
            paragraphs = "\n".join(e.text for e in peer_b.find_elements(self.By.CSS_SELECTOR, ".profile-card p"))
            return relationship_state(paragraphs)
        wait_until(refresh_b_relationship, "B's received acceptance through get_peer_profile", self.deadline, timeout=90)
        self.record("B_rendered_received_accepted_relationship")

    def cleanup(self) -> bool:
        complete = True
        for session in reversed(self.sessions):
            web = session.get("web")
            if web is not None:
                try:
                    web.quit()
                except Exception:
                    complete = False
        for session in reversed(self.sessions):
            process = session["process"]
            pgid, start_ticks = session["pgid"], session["start_ticks"]
            if group_has_owned_process(pgid, start_ticks):
                try:
                    os.killpg(pgid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
                group_wait(pgid, start_ticks, 8)
            if group_has_owned_process(pgid, start_ticks):
                try:
                    os.killpg(pgid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                group_wait(pgid, start_ticks, 3)
            try:
                process.wait(timeout=1)
            except subprocess.TimeoutExpired:
                complete = False
            if group_has_owned_process(pgid, start_ticks):
                complete = False
            if not port_is_free(4444 if session["name"] == "A" else 4445):
                complete = False
        return complete


def retain_driver_logs(runtime_root: Path, evidence_dir: Path) -> list[str]:
    """Copy tauri-driver output into the durable evidence directory."""
    retained: list[str] = []
    for source in sorted(runtime_root.glob("*/logs/tauri-driver.log")):
        label = source.parents[1].name
        destination_dir = evidence_dir / "driver-logs"
        destination_dir.mkdir(mode=0o700, exist_ok=True)
        os.chmod(destination_dir, 0o700)
        destination = destination_dir / f"{label}-tauri-driver.log"
        shutil.copy2(source, destination)
        os.chmod(destination, 0o600)
        retained.append(str(destination))
    return retained


def failure_details(exc: Exception) -> dict[str, str]:
    """Retain the concrete exception and traceback without changing its type."""
    return {
        "type": type(exc).__name__,
        "message": str(exc),
        "traceback": "".join(traceback.format_exception(type(exc), exc, exc.__traceback__)),
    }


def run_live(args: argparse.Namespace) -> int:
    binary = args.boru_bin.expanduser().resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise DriverError("Boru binary is missing or not executable")
    repo_root = Path(__file__).resolve().parents[2]
    source_sha, binary_sha = verify_source_provenance(
        repo_root, binary, args.remote_source_sha, args.remote_binary_sha256
    )
    if not os.environ.get("DISPLAY"):
        raise DriverError("run this Linux WebDriver fixture under xvfb-run")
    scratch_base = Path(os.environ.get("TMPDIR") or tempfile.gettempdir()).expanduser().resolve()
    if not scratch_base.is_dir():
        raise DriverError("configured scratch directory does not exist")
    scratch_base = validate_external_path(scratch_base, repo_root, "runtime scratch directory")
    artifacts_base = validate_external_path(args.artifacts_dir, repo_root, "artifacts directory")
    artifacts_base.mkdir(parents=True, exist_ok=True, mode=0o700)
    os.chmod(artifacts_base, 0o700)
    run_id = "friend-react-e2e-" + uuid.uuid4().hex
    evidence_dir = artifacts_base / run_id
    runtime_root = scratch_base / ("boru-friend-react-" + uuid.uuid4().hex)
    create_private_directory(runtime_root)
    try:
        create_private_directory(evidence_dir)
    except BaseException:
        shutil.rmtree(runtime_root, ignore_errors=True)
        raise
    deadline = time.monotonic() + bounded_timeout(args.run_timeout)
    evidence: dict[str, Any] = {
        "format_version": 2,
        "run_id": run_id,
        "scope": "react-tauri-invitation-and-acceptance",
        "outcome": "running",
        "source_commit": source_sha,
        "binary_sha256": binary_sha,
        "live_ui_attempted": True,
        "steps": [],
        "not_verified": [
            "decline lifecycle",
            "block and bypass rejection",
            "direct-message delivery",
            "profile persistence after close and reopen",
        ],
        "failure": None,
        "cleanup_complete": False,
    }
    lifecycle: ReactLifecycleRun | None = None
    started = time.monotonic()
    try:
        lifecycle = ReactLifecycleRun(binary, runtime_root, deadline)
        lifecycle.run()
        evidence["steps"] = lifecycle.steps
        evidence["outcome"] = "passed"
    except Exception as exc:
        evidence["steps"] = lifecycle.steps if lifecycle is not None else []
        evidence["failure"] = failure_details(exc)
        evidence["outcome"] = "failed"
    finally:
        cleanup_ok = lifecycle.cleanup() if lifecycle is not None else True
        try:
            evidence["driver_logs"] = retain_driver_logs(runtime_root, evidence_dir)
        except OSError as exc:
            evidence["driver_logs_error"] = f"{type(exc).__name__}: {exc}"
            cleanup_ok = False
        if cleanup_ok:
            try:
                shutil.rmtree(runtime_root)
            except OSError:
                cleanup_ok = False
        evidence["cleanup_complete"] = cleanup_ok
        evidence["duration_seconds"] = round(time.monotonic() - started, 3)
        if not cleanup_ok:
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
    parser.add_argument("--artifacts-dir", type=Path, required=True)
    parser.add_argument("--remote-source-sha", required=True)
    parser.add_argument("--remote-binary-sha256", required=True)
    parser.add_argument("--run-timeout", type=int, default=300)
    args = parser.parse_args(argv)
    try:
        bounded_timeout(args.run_timeout)
        if os.environ.get("BORU_FRIEND_E2E_ENABLED") != "1":
            raise DriverError("live execution is disabled; set BORU_FRIEND_E2E_ENABLED=1 only after provenance review")
        return run_live(args)
    except (DriverError, OSError, ValueError) as exc:
        print(f"friend React/Tauri fixture failed: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
