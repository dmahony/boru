#!/usr/bin/env python3
"""Opt-in isolated two-peer React/Tauri friend-lifecycle verification.

The live path drives two independent WebDriver sessions through shipped React
controls, then verifies a typed JavaScript-originated backend rejection and
same-profile restart persistence. It does not use Boru MCP, GUI injection,
SQLite seeding, or mocked IPC.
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
PROTECTED_PORTS = frozenset({1420})


class DriverError(RuntimeError):
    """A bounded UI assertion failed; messages must not contain peer data."""


def create_webdriver_session(webdriver: Any, remote_connection: Any, endpoint: str, options: Any) -> Any:
    remote_connection.set_timeout(60)
    try:
        return webdriver.Remote(command_executor=endpoint, options=options)
    finally:
        remote_connection.set_timeout(10)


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


def free_tcp_port() -> int:
    for _ in range(32):
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as listener:
            listener.bind(("127.0.0.1", 0))
            port = listener.getsockname()[1]
        if port not in PROTECTED_PORTS:
            return port
    raise DriverError("could not allocate a WebDriver port outside the protected-port set")


def port_is_free(port: int) -> bool:
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as listener:
            listener.bind(("127.0.0.1", port))
        return True
    except OSError:
        return False


def free_loopback_port() -> int:
    """Ask the kernel for a currently unused loopback port for this run."""
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as listener:
        listener.bind(("127.0.0.1", 0))
        return int(listener.getsockname()[1])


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
    def __init__(self, binary: Path, runtime_root: Path, deadline: float, binary_sha256: str):
        self.binary = binary
        self.runtime_root = runtime_root
        self.deadline = deadline
        self.binary_sha256 = binary_sha256
        self.sessions: list[dict[str, Any]] = []
        self.process_mapping: list[dict[str, Any]] = []
        self.steps: list[dict[str, Any]] = []
        self.cleanup_diagnostics: list[dict[str, Any]] = []
        try:
            from selenium import webdriver
            from selenium.webdriver.chrome.options import Options
            from selenium.webdriver.common.by import By
            from selenium.webdriver.remote.remote_connection import RemoteConnection
        except ImportError as exc:
            raise DriverError("Selenium is required on the Linux WebDriver host") from exc
        self.webdriver = webdriver
        self.Options = Options
        self.By = By
        RemoteConnection.set_timeout(10)

    def record(self, step: str, passed: bool = True) -> None:
        self.steps.append({"step": step, "passed": passed})

    def _button(self, web: Any, name: str, *, prefix: bool = False) -> Any:
        for button in web.find_elements(self.By.TAG_NAME, "button"):
            label = button.text.strip()
            if (name in label if prefix else label == name) and button.is_enabled():
                return button
        return False

    def click_button(self, web: Any, name: str, *, prefix: bool = False) -> None:
        try:
            button = wait_until(
                lambda: self._button(web, name, prefix=prefix),
                f"React button {name}",
                self.deadline,
            )
        except DriverError as exc:
            try:
                rendered = web.find_element(self.By.TAG_NAME, "body").text
            except Exception as diagnostic_exc:
                rendered = f"diagnostic unavailable: {type(diagnostic_exc).__name__}: {diagnostic_exc}"
            raise DriverError(f"{exc}; rendered body={rendered[:3000]!r}") from exc
        button.click()

    def _start_peer(self, label: str, port: int, native_port: int) -> Any:
        profile = self.runtime_root / label.lower()
        for directory in ("home", "data", "config", "cache", "state", "runtime", "tmp", "logs"):
            (profile / directory).mkdir(parents=True, exist_ok=True, mode=0o700)
            os.chmod(profile / directory, 0o700)
        env = os.environ.copy()
        env.update({
            "BORU_DESKTOP_LOG": str(profile / "logs" / "desktop.log"),
            "BORU_DEBUG": "0",
            "BORU_DM_TRACE_PATH": str(profile / "logs" / "network-stage.log"),
            "HOME": str(profile / "home"),
            "XDG_DATA_HOME": str(profile / "data"),
            "XDG_CONFIG_HOME": str(profile / "config"),
            "XDG_CACHE_HOME": str(profile / "cache"),
            "XDG_STATE_HOME": str(profile / "state"),
            "XDG_RUNTIME_DIR": str(profile / "runtime"),
            "TMPDIR": str(profile / "tmp"),
            "BORU_DESKTOP_LOG": str(profile / "logs" / "desktop.log"),
            "RUST_LOG": "off",
        })
        native_driver = shutil.which("WebKitWebDriver") or "/usr/bin/WebKitWebDriver"
        tauri_driver = shutil.which("tauri-driver")
        if not Path(native_driver).is_file() or tauri_driver is None:
            raise DriverError("tauri-driver and WebKitWebDriver are required on the Linux host")
        log = (profile / "logs" / "tauri-driver.log").open("wb")
        try:
            process = subprocess.Popen(
                [tauri_driver, "--native-driver", native_driver, "--port", str(port), "--native-port", str(native_port)],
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
        self.process_mapping.append({
            "label": label,
            "pid": process.pid,
            "process_group": identity[0],
            "process_start_ticks": identity[1],
            "webdriver_port": port,
            "native_port": native_port,
            "data_root": str(profile / "data"),
            "executable_path": str(self.binary),
            "executable_sha256": self.binary_sha256,
        })
        self.sessions.append({"name": label, "process": process, "pgid": identity[0], "start_ticks": identity[1], "port": port, "native_port": native_port, "web": None})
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
        endpoint = f"http://127.0.0.1:{port}"
        from selenium.webdriver.remote.remote_connection import RemoteConnection

        web = create_webdriver_session(self.webdriver, RemoteConnection, endpoint, options)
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
        try:
            wait_until(
                lambda: web.find_elements(self.By.CSS_SELECTOR, "h1#identity-title")
                or self._button(web, "Open profile"),
                "fresh or existing profile onboarding (h1#identity-title)",
                self.deadline,
                timeout=60,
            )
        except DriverError as exc:
            # Keep the failure useful without recording profile fields or peer IDs.
            try:
                (self.runtime_root / "onboarding-timeout.png").write_bytes(web.get_screenshot_as_png())
                title = web.execute_script("return document.querySelector('h1#identity-title')?.innerText || null")
            except Exception as diagnostic_error:
                title = f"diagnostic unavailable: {type(diagnostic_error).__name__}"
            raise DriverError(f"{exc}; rendered onboarding title={title!r}") from exc
        if self._button(web, "Open profile"):
            self.click_button(web, "Open profile")
        else:
            self.click_button(web, "Create profile")
            self.click_button(web, "Confirm and create")
        try:
            wait_until(lambda: self._button(web, "People", prefix=True), "opened profile workspace", self.deadline, timeout=90)
        except DriverError as exc:
            try:
                rendered = web.find_element(self.By.TAG_NAME, "body").text
            except Exception as diagnostic_exc:
                rendered = f"diagnostic unavailable: {type(diagnostic_exc).__name__}: {diagnostic_exc}"
            raise DriverError(f"{exc}; rendered body={rendered[:4000]!r}") from exc

    def own_profile_id(self, web: Any) -> str:
        self.click_button(web, "People", prefix=True)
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
        self.click_button(web, "My profile")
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

    def submit_invitation(self, web: Any, invitation: str, expected_peer: str) -> None:
        self.click_button(web, "Friends", prefix=True)
        field = wait_until(
            lambda: next(iter(web.find_elements(self.By.CSS_SELECTOR, "input[aria-label='Peer invitation']")), False),
            "peer invitation input",
            self.deadline,
        )
        field.clear()
        field.send_keys(invitation)
        self.click_button(web, "Accept invitation")
        status = self.status_text(web, "Invitation saved")
        if invitation_delivery_state(status) != "sent" or expected_peer not in status:
            raise DriverError("React did not report the invitation request as delivered")

    def incoming_request(self, web: Any, peer_id: str, action: str) -> Any:
        self.click_button(web, "Friends", prefix=True)
        self.click_button(web, "Refresh")
        return wait_until(
            lambda: next((row for row in web.find_elements(self.By.CSS_SELECTOR, "article.peer-row")
                if peer_id in row.text and any(b.text.strip() == action for b in row.find_elements(self.By.TAG_NAME, "button"))), False),
            f"incoming request with {action} control", self.deadline, timeout=60,
        )

    def run(self) -> None:
        ports = tuple(dict.fromkeys(free_tcp_port() for _ in range(4)))
        while len(ports) < 4:
            ports = tuple(dict.fromkeys((*ports, free_tcp_port())))
        if shutil.which("ss") is None:
            raise DriverError("ss is required to verify WebDriver port ownership")
        if any(not port_is_free(port) for port in ports):
            raise DriverError("a selected ephemeral WebDriver port is occupied; refusing to attach or launch")
        peer_a = self._start_peer("A", ports[0], ports[1])
        peer_b = self._start_peer("B", ports[2], ports[3])
        identity_a, identity_b = self.own_profile_id(peer_a), self.own_profile_id(peer_b)
        if identity_a == identity_b:
            raise DriverError("two disposable profiles rendered the same identity")
        self.record("independent_profiles_have_distinct_identities")

        # First invitation is deliberately declined; a fresh reverse invitation
        # then exercises the independent acceptance path.
        self.submit_invitation(peer_a, self.create_invitation(peer_b), identity_b)
        row = self.incoming_request(peer_b, identity_a, "Decline")
        next(b for b in row.find_elements(self.By.TAG_NAME, "button") if b.text.strip() == "Decline").click()
        declined = self.status_text(peer_b, "Friend request declined")
        if "delivery failed" in declined.casefold():
            raise DriverError("decline confirmation was not delivered")
        self.record("friend_request_declined_via_react")

        self.submit_invitation(peer_b, self.create_invitation(peer_a), identity_a)
        row = self.incoming_request(peer_a, identity_b, "Accept")
        next(b for b in row.find_elements(self.By.TAG_NAME, "button") if b.text.strip() == "Accept").click()
        accepted = self.status_text(peer_a, "Friend request accepted")
        if acceptance_delivery_state(accepted) != "sent" or identity_b not in accepted:
            raise DriverError("friend acceptance was not delivered")
        self.record("friend_request_accepted_via_react")

        self.click_button(peer_b, "View peer relationship")
        wait_until(lambda: self._button(peer_b, "Refresh relationship"), "peer relationship refresh control", self.deadline)
        def refresh_relationship() -> str | None:
            text = "\n".join(e.text for e in peer_b.find_elements(self.By.CSS_SELECTOR, ".profile-card p"))
            if relationship_state(text) == "friends": return "friends"
            self.click_button(peer_b, "Refresh relationship")
            time.sleep(0.25)
            return relationship_state("\n".join(e.text for e in peer_b.find_elements(self.By.CSS_SELECTOR, ".profile-card p")))
        wait_until(refresh_relationship, "B's received accepted relationship", self.deadline, timeout=90)
        self.record("acceptance_observed_by_other_process")

        # Exercise profile update through the shipped My profile form.
        self.click_button(peer_a, "My profile")
        name = f"E2E-{uuid.uuid4().hex[:10]}"
        field = wait_until(lambda: next(iter(peer_a.find_elements(self.By.CSS_SELECTOR, "input[aria-label='Profile display name']")), False), "profile display-name field", self.deadline)
        field.clear(); field.send_keys(name); self.click_button(peer_a, "Save profile")
        wait_until(lambda: any("Profile saved." in e.text for e in peer_a.find_elements(self.By.CSS_SELECTOR, "p[role='status']")), "profile save confirmation", self.deadline)
        self.record("profile_updated_through_react")

        # Start DM using the accepted-friend UI and send a unique message.
        self.click_button(peer_a, "Friends", prefix=True)
        self.click_button(peer_a, "Refresh")
        try:
            friend_row = wait_until(
                lambda: next((r for r in peer_a.find_elements(self.By.CSS_SELECTOR, "article.peer-row") if identity_b in r.text and self._button_in(r, "Message")), False),
                "accepted friend Message action",
                self.deadline,
                timeout=90,
            )
        except DriverError as exc:
            try:
                rendered = peer_a.find_element(self.By.TAG_NAME, "body").text
            except Exception as diagnostic_exc:
                rendered = f"diagnostic unavailable: {type(diagnostic_exc).__name__}: {diagnostic_exc}"
            raise DriverError(f"{exc}; Friends panel={rendered[:3000]!r}") from exc
        self._button_in(friend_row, "Message").click()
        composer = wait_until(lambda: next(iter(peer_a.find_elements(self.By.CSS_SELECTOR, "input[aria-label='Message']")), False), "DM composer", self.deadline)
        message = f"lifecycle-{uuid.uuid4().hex}"
        composer.send_keys(message); self.click_button(peer_a, "Send")
        wait_until(lambda: any(message in e.text for e in peer_a.find_elements(self.By.CSS_SELECTOR, ".messages article.message")), "local DM history", self.deadline)
        self.record("direct_message_started_and_sent")
        # A remote receipt is required; local send success alone is not delivery.
        self.click_button(peer_b, "Chats", prefix=True)
        snapshot_probe = peer_b.execute_async_script("""const done = arguments[arguments.length - 1];
          const peerId = arguments[0];
          window.__TAURI_INTERNALS__.invoke('get_app_snapshot')
            .then(value => {
              const directMessages = value?.snapshot?.direct_messages;
              const peer = Array.isArray(directMessages) ? directMessages.find(dm => dm.peer_id === peerId) : undefined;
              done({available:Array.isArray(directMessages),present:Boolean(peer),label:peer?.peer_name || ""});
            })
            .catch(() => done({available:false,present:false}));""", identity_a)
        self.record("remote_dm_backend_snapshot_available", bool(snapshot_probe.get("available")))
        self.record("remote_dm_backend_snapshot_contains_peer", bool(snapshot_probe.get("present")))
        self.record("remote_dm_backend_snapshot_has_display_label", bool(snapshot_probe.get("label")))
        if not snapshot_probe.get("available"):
            raise DriverError("authoritative app snapshot did not return direct-message entries")
        if not snapshot_probe.get("present"):
            raise DriverError("accepted peer missing from authoritative direct-message snapshot")
        label = str(snapshot_probe.get("label") or "")
        def room_render_probe():
            return peer_b.execute_script("""const label = arguments[0];
          const list = document.querySelector('nav.room-list');
          const buttons = list ? Array.from(list.querySelectorAll('button')) : [];
          let reactDmCount = null;
          const fiberKey = list && Object.keys(list).find(key => key.startsWith('__reactFiber$'));
          let fiber = fiberKey ? list[fiberKey] : null;
          while (fiber) {
            const directMessages = fiber.memoizedProps?.snapshot?.direct_messages;
            if (Array.isArray(directMessages)) { reactDmCount = directMessages.length; break; }
            fiber = fiber.return;
          }
          return {listPresent:Boolean(list),rowCount:buttons.length,labelRendered:buttons.some(button => (button.textContent || '').includes(label)),reactDmCount};""", label)
        render_probe = room_render_probe()
        self.record("remote_dm_room_list_present", bool(render_probe.get("listPresent")))
        self.record("remote_dm_room_list_has_rows", bool(render_probe.get("rowCount")))
        self.record("remote_dm_room_label_initially_rendered", bool(render_probe.get("labelRendered")))
        self.record("remote_dm_react_snapshot_has_peer_initially", bool(render_probe.get("reactDmCount")))
        try:
            remote_room = wait_until(lambda: next((b for b in peer_b.find_elements(self.By.CSS_SELECTOR, "nav.room-list button") if label and label in b.text), False), "remote DM conversation on B", self.deadline, timeout=5)
        except DriverError:
            self.record("remote_dm_room_row_rendered_before_resync", False)
            focus_probe = peer_b.execute_async_script("""const done = arguments[arguments.length - 1];
              const internals = window.__TAURI_INTERNALS__;
              if (!internals || typeof internals.invoke !== 'function') { done({snapshotCallSeen:false}); return; }
              const originalInvoke = internals.invoke;
              let snapshotCalls = 0;
              internals.invoke = function(command, ...args) {
                if (command === 'get_app_snapshot') snapshotCalls += 1;
                return originalInvoke.call(this, command, ...args);
              };
              window.dispatchEvent(new Event('focus'));
              setTimeout(() => { internals.invoke = originalInvoke; done({snapshotCallSeen:snapshotCalls > 0}); }, 1000);""")
            self.record("remote_dm_focus_resync_snapshot_call_seen", bool(focus_probe.get("snapshotCallSeen")))
            after_focus_probe = room_render_probe()
            self.record("remote_dm_react_snapshot_has_peer_after_focus", bool(after_focus_probe.get("reactDmCount")))
            try:
                remote_room = wait_until(lambda: next((b for b in peer_b.find_elements(self.By.CSS_SELECTOR, "nav.room-list button") if label and label in b.text), False), "remote DM conversation after focus resync", self.deadline, timeout=30)
            except DriverError:
                self.record("remote_dm_room_row_rendered_after_resync", False)
                raise
            self.record("remote_dm_room_row_rendered_after_resync", True)
        else:
            self.record("remote_dm_room_row_rendered_before_resync", True)
        self.record("remote_dm_room_row_rendered", True)
        remote_room.click()
        wait_until(lambda: any(message in e.text for e in peer_b.find_elements(self.By.CSS_SELECTOR, ".messages article.message")), "remote DM receipt on B", self.deadline, timeout=90)
        self.record("remote_peer_rendered_dm_receipt")

        self.click_button(peer_a, "People", prefix=True)
        friend_row = wait_until(lambda: next((r for r in peer_a.find_elements(self.By.CSS_SELECTOR, "article.peer-row") if identity_b in r.text and self._button_in(r, "Block")), False), "friend Block action", self.deadline)
        self._button_in(friend_row, "Block").click()
        wait_until(lambda: not any(identity_b in r.text for r in peer_a.find_elements(self.By.CSS_SELECTOR, "article.peer-row")), "blocked friend removed from accepted list", self.deadline)
        self.record("friend_blocked_via_react")
        # Invoke Tauri from the same WebView JS context, bypassing React controls.
        # The typed backend rejection is the security assertion.
        result = peer_a.execute_async_script("""const done = arguments[arguments.length - 1];
          window.__TAURI_INTERNALS__.invoke('friend_request', { args: { peerId: arguments[0], message: null } })
            .then(() => done({ok:true})).catch(e => done({ok:false,error:String(e)}));""", identity_b)
        if result.get("ok") or "BLOCKED_PEER" not in result.get("error", ""):
            raise DriverError("JavaScript-originated request bypass did not receive BLOCKED_PEER")
        self.record("javascript_bypass_rejected_with_blocked_peer")

        peer_a = self.restart_peer("A")
        self.click_button(peer_a, "People", prefix=True)
        self.click_button(peer_a, "My profile")
        saved_name = wait_until(lambda: next(iter(peer_a.find_elements(self.By.CSS_SELECTOR, ".profile-card h3")), False), "persisted profile after reopen", self.deadline)
        if saved_name.text.strip() != name:
            raise DriverError("edited profile display name did not survive process restart")
        self.record("profile_update_persisted_after_restart")
        blocked_profile = peer_a.execute_async_script("""const done = arguments[arguments.length - 1];
          window.__TAURI_INTERNALS__.invoke('get_peer_profile', { request: { peerId: arguments[0] } })
            .then(value => done({relationship:value.relationship})).catch(e => done({error:String(e)}));""", identity_b)
        if blocked_profile.get("relationship", "").casefold() != "blocked":
            raise DriverError("blocked relationship did not survive process restart")
        self.record("blocked_relationship_persisted_after_restart")
        self.click_button(peer_a, "Chats")
        room = wait_until(lambda: next((b for b in peer_a.find_elements(self.By.CSS_SELECTOR, "nav.room-list button") if identity_b in b.text), False), "persisted DM conversation after reopen", self.deadline)
        room.click()
        wait_until(lambda: any(message in e.text for e in peer_a.find_elements(self.By.CSS_SELECTOR, ".messages article.message")), "persisted DM history after reopen", self.deadline)
        self.record("dm_history_persisted_after_restart")

    def restart_peer(self, label: str) -> Any:
        session = next(item for item in self.sessions if item["name"] == label)
        port = session["port"]
        native_port = session["native_port"]
        web = session.get("web")
        if web is not None:
            web.quit()
        pgid, ticks = session["pgid"], session["start_ticks"]
        if group_has_owned_process(pgid, ticks):
            os.killpg(pgid, signal.SIGTERM)
            if not group_wait(pgid, ticks, 8):
                os.killpg(pgid, signal.SIGKILL)
                if not group_wait(pgid, ticks, 3):
                    raise DriverError(f"{label} process group did not stop for restart")
        self.sessions.remove(session)
        if not port_is_free(port) or not port_is_free(native_port):
            raise DriverError(f"{label} WebDriver ports remained occupied before restart")
        return self._start_peer(label, port, native_port)

    def _button_in(self, element: Any, name: str) -> Any:
        return next((button for button in element.find_elements(self.By.TAG_NAME, "button") if button.text.strip() == name and button.is_enabled()), False)

    def cleanup(self) -> bool:
        complete = True
        diagnostics: list[dict[str, Any]] = []
        for session in reversed(self.sessions):
            item: dict[str, Any] = {"name": session["name"], "port": session["port"]}
            web = session.get("web")
            if web is not None:
                try:
                    web.quit()
                    item["webdriver_quit"] = "returned"
                except Exception as exc:
                    item["webdriver_quit"] = "raised"
                    item["webdriver_quit_error_type"] = type(exc).__name__
            else:
                item["webdriver_quit"] = "not_created"
            process = session["process"]
            pgid, start_ticks = session["pgid"], session["start_ticks"]
            if group_has_owned_process(pgid, start_ticks):
                try:
                    os.killpg(pgid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
                except OSError as exc:
                    item["sigterm_error_type"] = type(exc).__name__
                item["stopped_after_sigterm"] = group_wait(pgid, start_ticks, 8)
            else:
                item["stopped_after_sigterm"] = True
            if group_has_owned_process(pgid, start_ticks):
                try:
                    os.killpg(pgid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                except OSError as exc:
                    item["sigkill_error_type"] = type(exc).__name__
                item["stopped_after_sigkill"] = group_wait(pgid, start_ticks, 3)
            else:
                item["stopped_after_sigkill"] = True
            try:
                process.wait(timeout=1)
                item["process_reaped"] = True
            except subprocess.TimeoutExpired:
                item["process_reaped"] = False
                item["process_wait_error_type"] = "TimeoutExpired"
            except OSError as exc:
                item["process_reaped"] = False
                item["process_wait_error_type"] = type(exc).__name__
            item["owned_group_alive"] = group_has_owned_process(pgid, start_ticks)
            item["port_free"] = port_is_free(session["port"])
            item["native_port_free"] = port_is_free(session["native_port"])
            if not item["process_reaped"] or item["owned_group_alive"] or not item["port_free"] or not item["native_port_free"]:
                complete = False
            diagnostics.append(item)
        self.cleanup_diagnostics = diagnostics
        return complete


def retain_driver_logs(runtime_root: Path, evidence_dir: Path) -> list[str]:
    """Copy tauri-driver output into the durable evidence directory."""
    retained: list[str] = []
    for source in sorted(runtime_root.glob("*/logs/*.log")):
        label = source.parents[1].name
        destination_dir = evidence_dir / "driver-logs"
        destination_dir.mkdir(mode=0o700, exist_ok=True)
        os.chmod(destination_dir, 0o700)
        destination = destination_dir / f"{label}-{source.name}"
        shutil.copy2(source, destination)
        os.chmod(destination, 0o600)
        retained.append(str(destination))
    return retained


def retain_onboarding_screenshot(runtime_root: Path, evidence_dir: Path) -> str | None:
    """Retain private screenshots captured at onboarding/workspace transitions."""
    candidates = ("onboarding-timeout.png", "workspace-timeout.png")
    source = next((runtime_root / name for name in candidates if (runtime_root / name).is_file()), None)
    if source is None:
        return None
    destination_dir = evidence_dir / "diagnostics"
    destination_dir.mkdir(mode=0o700, exist_ok=True)
    os.chmod(destination_dir, 0o700)
    destination = destination_dir / source.name
    shutil.copy2(source, destination)
    os.chmod(destination, 0o600)
    return str(destination)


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
        "scope": "react-tauri-two-peer-friend-lifecycle",
        "outcome": "running",
        "source_commit": source_sha,
        "binary_sha256": binary_sha,
        "live_ui_attempted": True,
        "steps": [],
        "not_verified": [],
        "failure": None,
        "cleanup_complete": False,
    }
    lifecycle: ReactLifecycleRun | None = None
    started = time.monotonic()
    try:
        lifecycle = ReactLifecycleRun(binary, runtime_root, deadline, binary_sha)
        lifecycle.run()
        evidence["steps"] = lifecycle.steps
        evidence["outcome"] = "passed"
    except Exception as exc:
        evidence["steps"] = lifecycle.steps if lifecycle is not None else []
        evidence["failure"] = failure_details(exc)
        evidence["outcome"] = "failed"
    finally:
        cleanup_ok = True
        if lifecycle is not None:
            try:
                cleanup_ok = lifecycle.cleanup()
            except Exception as exc:
                cleanup_ok = False
                evidence["cleanup_error"] = failure_details(exc)
            evidence["cleanup_diagnostics"] = lifecycle.cleanup_diagnostics
            evidence["process_mapping"] = lifecycle.process_mapping
        try:
            evidence["driver_logs"] = retain_driver_logs(runtime_root, evidence_dir)
            screenshot = retain_onboarding_screenshot(runtime_root, evidence_dir)
            if screenshot is not None:
                evidence["onboarding_screenshot"] = screenshot
        except OSError as exc:
            evidence["driver_logs_error"] = f"{type(exc).__name__}: {exc}"
            cleanup_ok = False
        if cleanup_ok:
            try:
                shutil.rmtree(runtime_root)
            except OSError:
                cleanup_ok = False
        evidence["cleanup_complete"] = cleanup_ok
        completed = {item["step"] for item in evidence["steps"]}
        rows = {
            "friend_request_declined": "friend_request_declined_via_react",
            "friend_request_accepted": "friend_request_accepted_via_react",
            "blocked_peer_bypass_rejection": "javascript_bypass_rejected_with_blocked_peer",
            "dm_remote_receipt": "remote_peer_rendered_dm_receipt",
            "profile_update": "profile_updated_through_react",
            "profile_update_restart_persistence": "profile_update_persisted_after_restart",
            "block_restart_persistence": "blocked_relationship_persisted_after_restart",
            "dm_history_restart_persistence": "dm_history_persisted_after_restart",
        }
        evidence["not_verified"] = [row for row, step in rows.items() if step not in completed]
        evidence["duration_seconds"] = round(time.monotonic() - started, 3)
        if not cleanup_ok:
            evidence["outcome"] = "failed"
            evidence["cleanup_failure"] = "owned process cleanup did not complete"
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
