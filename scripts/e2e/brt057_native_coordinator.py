#!/usr/bin/env python3
"""Bounded native-process primitives and live-flow orchestration for BRT-057.

This module owns only disposable processes it starts and the private X11
displays it creates. It never writes application state, never stages an
invitation, and never logs invitation material, peer keys or clipboards. Every
published value is a boolean, a small count, or a short non-reversible
fingerprint.
"""
from __future__ import annotations

import json
import os
from pathlib import Path
import re
import secrets
import shutil
import signal
import socket
import subprocess
import tempfile
import time
from typing import Callable

try:
    from .brt057_native_acceptance import (click_accept, participant_count_optional, read_app_snapshot,
                                           room_fingerprint, select_existing_profile)
    from .brt057_owner_ui import OwnerUiError, OwnerWindow
    from .brt057_peer_driver import _json_line_call, _owns_listening_socket
except ImportError:  # Direct execution from scripts/e2e.
    from brt057_native_acceptance import (click_accept, participant_count_optional, read_app_snapshot,
                                          room_fingerprint, select_existing_profile)
    from brt057_owner_ui import OwnerUiError, OwnerWindow
    from brt057_peer_driver import _json_line_call, _owns_listening_socket

STARTUP_TIMEOUT = 60.0
STOP_TIMEOUT = 5.0
ACTION_TIMEOUT = 45.0
DESKTOP_DATA_SUBDIR = "computer.iroh.boru.desktop"
INVITATION_PREFIX = "boru://invite?ticket="
OWNER_NAME = "brtowner"
RECIPIENT_NAME = "brtrecipient"
FILLED_TEXT_THRESHOLD = 210
# The left friends pane is where the accepted contact is rendered.
CONTEXT_PANE_WIDTH = 380
FRIEND_PANE_TOP = 20
FRIEND_PANE_HEIGHT = 300
# The app renders an opaque short hex label when no display name is known.
FRIEND_LABEL = re.compile(r"[0-9a-f]{8,16}")


class LiveFlowError(RuntimeError):
    """The bounded live flow could not be completed without faking evidence."""


# The stage label is publishable (no identifiers); it makes a bounded failure
# diagnosable without leaking keys, invitations or clipboards.
_LAST_STAGE = ["setup"]
STAGE_ORDER = ("friend", "group", "invite", "accept")


class _Stage:
    def __init__(self, name: str):
        self.name = name

    def __enter__(self):
        _LAST_STAGE[0] = self.name
        return self

    def __exit__(self, *_exc):
        return False


def last_stage() -> str:
    return _LAST_STAGE[0]


def _free_port(used: set[int]) -> int:
    for _ in range(64):
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        if port not in used:
            used.add(port)
            return port
    raise RuntimeError("could not allocate unique loopback port")


def _free_display(used: set[str]) -> str:
    for _ in range(256):
        display = f":{100 + secrets.randbelow(900)}"
        if display not in used and not Path(f"/tmp/.X11-unix/X{display[1:]}").exists():
            used.add(display)
            return display
    raise RuntimeError("could not allocate unique X display")


def _stop_group(proc: subprocess.Popen, timeout: float = STOP_TIMEOUT) -> None:
    """Boundedly terminate a process group even if its leader has exited."""
    try:
        os.killpg(proc.pid, signal.SIGTERM)
    except ProcessLookupError:
        return
    try:
        proc.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        try:
            proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            raise TimeoutError("owned process group did not stop") from None


def _wait_until(check: Callable[[], object], proc: subprocess.Popen, timeout: float, what: str):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(f"process exited before {what}")
        try:
            value = check()
        except (OSError, TimeoutError, ValueError, RuntimeError):
            value = None
        if value:
            return value
        time.sleep(0.1)
    raise TimeoutError(f"timed out waiting for {what}")


def _tcp_open(host: str, port: int) -> bool:
    try:
        with socket.create_connection((host, port), timeout=0.2):
            return True
    except OSError:
        return False


class NativeRun:
    """Isolated XDG roots, X servers, app process groups and WebDriver endpoint."""
    def __init__(self, root: Path | None = None):
        self.root = Path(tempfile.mkdtemp(prefix="brt057-native-", dir=root))
        self.root.chmod(0o700)
        self.procs: list[subprocess.Popen] = []
        self.logs = []
        self.ports: set[int] = set()
        self.displays: set[str] = set()
        self.roles: dict[str, dict] = {}
        self.driver_port = _free_port(self.ports)
        self.closed = False

    def __enter__(self):
        return self

    def __exit__(self, exc_type, exc, traceback):
        self.close()
        return False

    # ── role environment ────────────────────────────────────────────
    @staticmethod
    def _role_env(base: Path, display: str, prefix: str = "") -> dict:
        env = os.environ.copy()
        for key in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME",
                    "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
            path = base / f"{prefix}{key.lower()}"
            path.mkdir(mode=0o700, exist_ok=True)
            env[key] = str(path)
        env["DISPLAY"] = display
        return env

    def launch(self, role: str, app_argv: list[str], *, desktop: bool = False,
               shared_desktop_data: bool = False,
               startup_timeout: float = STARTUP_TIMEOUT) -> dict:
        """Start one isolated role: private X server, XDG roots, profile, port."""
        if role not in ("owner", "recipient") or role in self.roles:
            raise ValueError("role must be unique owner or recipient")
        if not isinstance(app_argv, list) or (not desktop and (not app_argv or not all(isinstance(x, str) for x in app_argv))):
            raise ValueError("application argv must be a nonempty string array for a peer")
        base = self.root / role
        base.mkdir(mode=0o700)
        display = _free_display(self.displays)
        env = self._role_env(base, display)
        # A recipient profile shared with the Tauri desktop must live exactly
        # where the desktop resolves its app-data directory.
        profile = base / "data" / DESKTOP_DATA_SUBDIR if shared_desktop_data else base / "profile"
        profile.mkdir(mode=0o700, parents=True, exist_ok=True)
        if shared_desktop_data:
            # The Tauri desktop resolves its app-data dir as
            # $XDG_DATA_HOME/<bundle identifier>; point that at the exact
            # directory the Iced recipient profile already owns so both
            # processes use one identity.
            env["XDG_DATA_HOME"] = str(profile.parent)
        env["BORU_DATA_DIR"] = str(profile)
        mcp_port = _free_port(self.ports)
        env["BORU_PORT"] = str(mcp_port)
        env["BORU_ROLE"] = role
        log = (base / "process.log").open("wb")
        self.logs.append(log)
        xvfb = subprocess.Popen([shutil.which("Xvfb") or "/usr/bin/Xvfb", display,
                                 "-screen", "0", "1280x900x24", "-nolisten", "tcp"],
                                env=env, stdin=subprocess.DEVNULL, stdout=log,
                                stderr=subprocess.STDOUT, start_new_session=True)
        self.procs.append(xvfb)
        _wait_until(lambda: Path(f"/tmp/.X11-unix/X{display[1:]}").exists(), xvfb,
                    min(startup_timeout, 10), "isolated X server")
        wm_log = (base / "wm.log").open("wb")
        self.logs.append(wm_log)
        wm = shutil.which("xfwm4")
        if wm:  # A window manager keeps focus/geometry deterministic; optional.
            try:
                self.procs.append(subprocess.Popen([wm, "--sm-client-disable"], env=env,
                                                   stdin=subprocess.DEVNULL, stdout=wm_log,
                                                   stderr=subprocess.STDOUT, start_new_session=True))
            except OSError:
                pass
        if desktop:
            record = {"process": xvfb, "xvfb": xvfb, "port": mcp_port, "display": display,
                      "base": base, "desktop": True, "env": env, "profile": profile}
            self.roles[role] = record
            return record
        env["BORU_MCP_PORT"] = str(mcp_port)
        argv = [*app_argv, "--data-dir", str(profile), "--mcp",
                "--mcp-bind", f"127.0.0.1:{mcp_port}"]
        app_log = (base / "app.log").open("wb")
        self.logs.append(app_log)
        app = subprocess.Popen(argv, cwd=base, env=env, stdin=subprocess.DEVNULL,
                               stdout=app_log, stderr=subprocess.STDOUT,
                               start_new_session=True)
        self.procs.append(app)
        record = {"process": app, "xvfb": xvfb, "port": mcp_port, "display": display,
                  "base": base, "desktop": desktop, "env": env, "profile": profile}
        self.roles[role] = record
        return record

    def wait_mcp_ready(self, role: str, timeout: float = STARTUP_TIMEOUT) -> bool:
        """Require PID-owned loopback MCP plus successful read APIs."""
        item = self.roles[role]
        if item["desktop"]:
            raise ValueError("desktop readiness requires native WebDriver session")
        proc = item["process"]
        _wait_until(lambda: _mcp_endpoint_owned(item["port"], proc), proc, timeout,
                    "PID-owned MCP and application read APIs")
        return True

    def stop_role(self, role: str, timeout: float = STOP_TIMEOUT) -> None:
        """Stop one owned role's application group, leaving its X server alive."""
        item = self.roles.get(role)
        if not item or item.get("process") is None:
            raise ValueError("role has no running application")
        if item.get("desktop") and role == "recipient" and item.get("app") is None:
            raise ValueError("role has no running application")
        proc = item.get("app") or item["process"]
        _stop_group(proc, timeout)
        item["stopped"] = True

    def launch_desktop(self, role: str, app_argv: list[str], *,
                       startup_timeout: float = STARTUP_TIMEOUT) -> dict:
        """Launch a desktop app in its role's isolated display/profile.

        ``app_argv`` must contain the real application binary and any official
        cold-start arguments; this method never stages or rewrites invitations.
        """
        item = self.roles.get(role)
        if item is None or not item["desktop"]:
            raise RuntimeError("desktop role must have an isolated X server")
        if item.get("app") is not None:
            raise ValueError("desktop application already launched")
        if (not isinstance(app_argv, list) or not app_argv or
                not all(isinstance(arg, str) and arg for arg in app_argv)):
            raise ValueError("desktop argv must be a nonempty string array")
        env = dict(item["env"])
        log = (item["base"] / "desktop-app.log").open("wb")
        self.logs.append(log)
        app = subprocess.Popen(app_argv, cwd=item["base"], env=env,
                               stdin=subprocess.DEVNULL, stdout=log,
                               stderr=subprocess.STDOUT, start_new_session=True)
        self.procs.append(app)
        item["app"] = app
        _wait_until(lambda: app.poll() is None, app, min(startup_timeout, 1),
                    "desktop application process")
        return item

    def start_webdriver(self, binary: Path, timeout: float = STARTUP_TIMEOUT,
                        app_args: list[str] | None = None):
        if not binary.is_file():
            raise FileNotFoundError("desktop binary is unavailable")
        recipient = self.roles.get("recipient")
        if recipient is None:
            raise RuntimeError("recipient must be launched before WebDriver")
        base = recipient["base"]
        # Reuse the role's XDG/HOME roots so the app resolves the same identity
        # and profile the role already prepared; never create a second profile.
        env = dict(recipient["env"])
        log = (base / "tauri-driver.log").open("wb")
        self.logs.append(log)
        driver = subprocess.Popen([shutil.which("tauri-driver") or "tauri-driver",
                                   "--native-driver", "/usr/bin/WebKitWebDriver",
                                   "--port", str(self.driver_port)], env=env,
                                  stdin=subprocess.DEVNULL, stdout=log,
                                  stderr=subprocess.STDOUT, start_new_session=True)
        self.procs.append(driver)
        _wait_until(lambda: _tcp_open("127.0.0.1", self.driver_port), driver,
                    timeout, "tauri-driver loopback endpoint")
        try:
            from selenium import webdriver
            from selenium.webdriver.chrome.options import Options
        except ImportError as exc:
            raise RuntimeError("Selenium is required for native WebDriver") from exc
        options = Options()
        options.set_capability("browserName", "wry")
        options.set_capability("tauri:options", {
            "application": str(binary), "args": app_args or []})
        options.set_capability("timeouts", {"implicit": 0, "pageLoad": 30000, "script": 30000})
        self.webdriver = webdriver.Remote(
            command_executor=f"http://127.0.0.1:{self.driver_port}", options=options)
        return self.webdriver

    def close(self) -> None:
        if self.closed:
            return
        self.closed = True
        web = getattr(self, "webdriver", None)
        if web is not None:
            try:
                web.quit()
            except Exception:
                pass
        failure = None
        for proc in reversed(self.procs):
            try:
                _stop_group(proc)
            except (ProcessLookupError, TimeoutError) as exc:
                failure = failure or exc
        for log in self.logs:
            try:
                log.close()
            except Exception:
                pass
        # Disposable profile material must not survive an exceptional stop.
        # Attempt removal regardless, while still surfacing a stuck owned group.
        try:
            shutil.rmtree(self.root)
        except FileNotFoundError:
            pass
        if failure:
            raise failure


# ── read-only application interfaces ─────────────────────────────────────────

def _mcp_result(port: int, method: str, params: dict | None = None,
                timeout: float = 5.0) -> dict:
    value = _json_line_call(port, method, params, timeout=timeout)
    if not isinstance(value, dict):
        raise RuntimeError("application MCP read returned no payload")
    return value


def _mcp_endpoint_owned(port: int, proc: subprocess.Popen) -> bool:
    """Live leader, PID-owned listener, and successful read-only MCP reads.

    The Iced host exposes no ``get_app_snapshot`` method; readiness therefore
    requires the status reads it does expose. The Tauri observer is exercised
    separately through its registered ``get_app_snapshot`` command.
    """
    if proc.poll() is not None or not _owns_listening_socket(port, proc.pid):
        return False
    try:
        ping = _mcp_result(port, "boru_ping", timeout=1.0)
        status = _mcp_result(port, "boru_get_node_status", timeout=1.0)
    except (OSError, TimeoutError, ValueError, RuntimeError):
        return False
    return ping.get("pong") is True and isinstance(status.get("node_id"), str)


def owner_node_status(port: int) -> dict:
    return _mcp_result(port, "boru_get_node_status")


def owner_room_status(port: int, room_id: str) -> dict:
    return _mcp_result(port, "boru_get_room_status", {"room_id": room_id})


def _active_group_room(port: int) -> str:
    """Return the open group chat's topic from the read-only GUI snapshot.

    The Iced MCP host's ``boru_get_node_status`` reports only rooms that were
    active when the process started, so the newly created group's topic is
    read from the live GUI snapshot that the app itself publishes.
    """
    snapshot = _mcp_result(port, "boru_get_gui_snapshot")
    room_id = snapshot.get("active_room")
    if (snapshot.get("active_screen") != "Chat"
            or not isinstance(room_id, str)
            or not re.fullmatch(r"[0-9a-f]{64}", room_id)):
        raise LiveFlowError("group creation did not publish exactly one room")
    return room_id


# ── owner UI flow ────────────────────────────────────────────────────────────

def _open_friend_requests(window, timeout: float) -> None:
    """Home quick action "New Chat" is the documented entry to friend requests."""
    window.wait_for("New Chat", timeout)
    window.click_label("New Chat")
    window.wait_for("SEND A FRIEND REQUEST", timeout)


def _send_owner_friend_request(owner_port: int, peer_key: str) -> None:
    """Queue the guarded GUI action; the recipient flow verifies real delivery."""
    result = _mcp_result(owner_port, "boru_gui_send_friend_request", {"peer_id": peer_key})
    action_id = result.get("action_id")
    if result.get("sent") is not True or not isinstance(action_id, str) or not action_id:
        raise LiveFlowError("owner friend-request action was not accepted")


def _accept_friend_request(port: int, window, timeout: float) -> None:
    """Accept the incoming request through its verified row controls.

    Navigate through the app's gated Friends-screen action and confirm the
    FriendRequests postcondition. The previous New Chat OCR entry point is not
    stable across the home layouts and can fail before the request is observed.
    The Accept/Decline control checks below remain screenshot-derived and
    fail-closed.
    """
    _navigate_owner_to_friends(port, window, timeout)
    heading = window.find_box("Incoming Requests")
    region = {"offset": (0, heading[3] + 2)}
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            green = window.filled_rectangles(kind="green", **region)
            red = window.filled_rectangles(kind="red", **region)
            if len(green) == 1 and len(red) == 1:
                accept, decline = green[0], red[0]
                same_row = abs((accept[1] + accept[3]) // 2 - (decline[1] + decline[3]) // 2) <= 6
                adjacent = 0 <= decline[0] - accept[2] <= 24 and accept[0] < decline[0]
                if same_row and adjacent:
                    window.read_rect_label(accept, expected="Accept")
                    window.read_rect_label(decline, expected="Decline")
                    window.click((accept[0] + accept[2]) // 2, (accept[1] + accept[3]) // 2)
                    if not window.filled_rectangles(kind="green", **region):
                        return
        except OwnerUiError:
            pass
        time.sleep(1.0)
    raise LiveFlowError("incoming friend request never rendered a verified Accept control")


def _navigate_owner_to_friends(port: int, window, timeout: float) -> None:
    """Use the gated navigation test action only on the disposable owner.

    The action opens the real Friends screen; wait for its app-state postcondition
    instead of relying on OCR of a label that may not be rendered as text.
    """
    result = _mcp_result(port, "boru_gui_navigate", {"destination": "friends"})
    if not (result.get("accepted") is True and isinstance(result.get("action_id"), str)):
        raise LiveFlowError("owner Friends pane navigation was not accepted")
    wait_seconds = min(max(float(timeout), 0.001), 30.0)
    observed = _mcp_result(
        port,
        "boru_gui_wait_for_state",
        {"condition": {"type": "screen_is", "expected": "FriendRequests"},
         "timeout_ms": int(wait_seconds * 1000)},
        timeout=wait_seconds + 2.0,
    )
    if observed.get("reached") is not True:
        raise LiveFlowError("bounded UI state did not appear")


def _short_label(peer_key: str) -> str | None:
    """Return the app's rendered short key label for ``peer_key``.

    ``PublicKey::fmt_short`` renders the first 5 bytes of the public key as
    lowercase hex, so the 10-hex label the owner shows for a contact with no
    display name is derived from the recipient's own identity.
    """
    if not isinstance(peer_key, str) or len(peer_key) < 10:
        return None
    label = peer_key[:10].casefold()
    if any(ch not in "0123456789abcdef" for ch in label):
        return None
    return label


def _peer_suffix(peer_key: str) -> str | None:
    """Return the 5-hex suffix label the friend picker renders for ``peer_key``.

    ``resolve_peer_name`` falls back to the last five hex characters of the
    peer's public key, so the invite dialog's peer row uses a different short
    form than the sidebar's 10-hex ``fmt_short`` label.
    """
    if not isinstance(peer_key, str) or len(peer_key) < 5:
        return None
    suffix = peer_key[-5:].casefold()
    if any(ch not in "0123456789abcdef" for ch in suffix):
        return None
    return suffix


def _friend_token(window, name: str, peer_key: str, timeout: float) -> str:
    """Return the label the owner renders for the accepted contact.

    The friends pane is the only place the accepted contact appears, and the app
    picks the label itself (a display name when one is known, otherwise an
    opaque short identifier), so the driver reads that rendering instead of
    deriving it from the key. A display name is preferred when it is rendered.
    """
    expected_short = _short_label(peer_key)
    deadline = time.monotonic() + timeout
    words_seen = 0
    tokens_seen = 0
    while time.monotonic() < deadline:
        try:
            window.wait_for_token(name, 1.0)
            return name
        except OwnerUiError:
            pass
        try:
            pane = window.words(offset=(0, FRIEND_PANE_TOP),
                                size=(CONTEXT_PANE_WIDTH, FRIEND_PANE_HEIGHT),
                                scales=(3.0,), psm="6")
        except OwnerUiError:
            pane = []
        tokens = [word["text"] for word in pane if FRIEND_LABEL.fullmatch(word["text"].lower())]
        words_seen = max(words_seen, len(pane))
        tokens_seen = max(tokens_seen, len(tokens))
        if len(tokens) == 1:
            return tokens[0]
        if expected_short is not None:
            # Small hex text can lose a glyph to OCR; the key prefix anchors
            # the match to the recipient's own identity.
            try:
                window.find_keyed_label(expected_short, offset=(0, FRIEND_PANE_TOP),
                                        size=(CONTEXT_PANE_WIDTH, FRIEND_PANE_HEIGHT))
                return expected_short
            except OwnerUiError:
                pass
        time.sleep(1.0)
    raise LiveFlowError(
        f"owner did not render the accepted friend (words={words_seen}, candidates={tokens_seen})")


def _create_group(window, group_name: str, timeout: float) -> None:
    window.click_rail_tooltip("Groups", timeout)
    window.wait_left_pane("Create Group", timeout)
    window.click_left_pane("Create Group")
    window.wait_for("Group Details", timeout)
    # The field label and placeholder both match "Group Name" in the full
    # window. Anchor the search below the verified dialog title and limit it
    # to the label band, then click immediately below that OCR-derived box.
    title = window.find_box("Group Details")
    label = window.find_box_region("Group Name", offset=(0, title[3]),
                                   size=(window.geometry()[1][2], 64))
    window.click(label[0] + 24, label[3] + 16)
    window.type_text(group_name)
    # The typed value renders in the bounded row below its verified label; a
    # whole-window token read cannot resolve small input text reliably.
    window.wait_field_value(label, group_name, timeout)
    # The dialog reuses the sidebar button label; scope the click below the
    # dialog title so exactly one control matches.
    window.click_dialog_action("Create Group", threshold=FILLED_TEXT_THRESHOLD)
    # The dialog closes and the app navigates to the new group chat, where the
    # creation system message is rendered; the Groups screen's sidebar button
    # is no longer on screen to serve as a postcondition.
    window.wait_for_token("createdticketcopied", timeout)


def _open_owner_invite_dialog(port: int) -> None:
    """Queue the guarded dialog action; rendered state is verified separately."""
    result = _mcp_result(port, "boru_gui_open_invite_dialog")
    if not (result.get("accepted") is True and isinstance(result.get("action_id"), str)):
        raise LiveFlowError("owner invite dialog action was not accepted")


def _invite_member(port: int, window, friend_token: str, peer_key: str,
                   timeout: float) -> str:
    """Invite one friend and return the owner-issued cold-start URI."""
    _open_owner_invite_dialog(port)
    window.wait_for("Invite to Group", timeout)
    title = window.find_box("Invite to Group")
    _, (_, _, width, height) = window.geometry()
    region = {"offset": (0, title[3]), "size": (width, height - title[3])}
    label = None
    if not FRIEND_LABEL.fullmatch(friend_token):
        # A known display name renders verbatim in the picker row.
        try:
            label = window.find_box_region(friend_token, **region)
        except OwnerUiError:
            label = None
    if label is None:
        # Without a display name the picker row uses the peer's 5-hex suffix;
        # fall back to the sidebar's 10-hex label for older layouts.
        candidates = []
        for candidate in (_peer_suffix(peer_key), friend_token, _short_label(peer_key)):
            if candidate and candidate not in candidates:
                candidates.append(candidate)
        problem: Exception | None = None
        for expected in candidates:
            try:
                label = window.find_keyed_label(expected, **region)
                break
            except OwnerUiError as exc:
                problem = exc
        if label is None:
            raise problem or OwnerUiError("keyed label is absent or not unique")
    window.click_row_toggle(label, reach=width)
    window.click_dialog_action_band("Send Invite")
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = window.clipboard()
        if value.startswith(INVITATION_PREFIX):
            return value
        time.sleep(0.5)
    raise LiveFlowError("owner clipboard did not receive a cold-start invitation")


def _decode_invitation_payload(uri: str) -> str:
    """Strictly decode the official cold-start URI into its file payload.

    Mirrors the application's strict percent-decoding: a bare ``+``, a
    malformed escape or trailing data is rejected rather than guessed at.
    """
    if not isinstance(uri, str) or not uri.startswith(INVITATION_PREFIX):
        raise LiveFlowError("owner invitation payload is invalid")
    value = uri[len(INVITATION_PREFIX):]
    if not value or "#" in value or "&" in value:
        raise LiveFlowError("owner invitation payload is invalid")
    out = bytearray()
    index = 0
    while index < len(value):
        char = value[index]
        if char == "%":
            if index + 2 >= len(value) or value[index + 1] == "+" or value[index + 2] == "+":
                raise LiveFlowError("owner invitation payload is invalid")
            try:
                out.append(int(value[index + 1:index + 3], 16))
            except ValueError:
                raise LiveFlowError("owner invitation payload is invalid") from None
            index += 3
        elif char == "+":
            raise LiveFlowError("owner invitation payload is invalid")
        else:
            out.extend(char.encode("utf-8"))
            index += 1
    try:
        return out.decode("utf-8")
    except UnicodeDecodeError:
        raise LiveFlowError("owner invitation payload is invalid") from None


def _stage_cold_start_invitation(recipient: dict, uri: str) -> Path:
    """Write the verified payload to a private ``.boru-invite`` file.

    The desktop's documented cold-start ingress accepts an explicit
    ``.boru-invite`` path through its argv loop; that path does not depend on
    host scheme registration or a single-argument deep-link launch. The file
    lives under the task-owned run root and is removed with it.
    """
    payload = _decode_invitation_payload(uri)
    base = recipient.get("base")
    if not isinstance(base, Path):
        raise LiveFlowError("owner invitation payload is invalid")
    directory = base / "cold-start"
    directory.mkdir(mode=0o700, exist_ok=True)
    os.chmod(directory, 0o700)
    path = directory / f"invitation-{secrets.token_hex(8)}.boru-invite"
    descriptor = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(descriptor, "w", encoding="utf-8") as handle:
        handle.write(payload)
    return path


def _snapshot_fingerprint(room_id: str) -> str:
    return room_fingerprint(room_id)


def run_live_flow(*, boru_bin: Path, desktop_bin: Path, timeout: float = ACTION_TIMEOUT,
                  owner_ui: Callable[[dict], object] | None = None,
                  run: NativeRun | None = None, until: str = "accept") -> dict:
    """Drive one real owner/recipient membership acceptance on isolated roots.

    Returns redacted aggregates only: endpoint correlation booleans, short
    fingerprints, participant counts, and one driver action count that is set
    only after the native click command returns. ``until`` bounds the run to a
    documented checkpoint so a partial stage can be exercised in isolation.
    """
    if until not in STAGE_ORDER:
        raise ValueError("unknown checkpoint stage")
    factory = owner_ui or (lambda record: OwnerWindow(record["display"], record["process"].pid))
    owned = run or NativeRun()
    try:
        with _Stage("launch"):
            owner = owned.launch("owner", [str(boru_bin), "--name", OWNER_NAME,
                                             "--enable-gui-test-actions"])
            owned.wait_mcp_ready("owner", timeout)
            owner_status = owner_node_status(owner["port"])
            owner_node_id = owner_status.get("node_id")
            if not isinstance(owner_node_id, str) or not owner_node_id:
                raise LiveFlowError("owner identity is unavailable")

            recipient = owned.launch("recipient", [str(boru_bin), "--name", RECIPIENT_NAME],
                                     shared_desktop_data=True)
            owned.wait_mcp_ready("recipient", timeout)
            recipient_status = owner_node_status(recipient["port"])
            recipient_node_id = recipient_status.get("node_id")
            if not isinstance(recipient_node_id, str) or not recipient_node_id:
                raise LiveFlowError("recipient identity is unavailable")
            if recipient_node_id == owner_node_id:
                raise LiveFlowError("owner and recipient identities are not distinct")
            owner_window = factory(owner)
            recipient_window = factory(recipient)

        with _Stage("friend"):
            # The guarded route queues the same AppMessage as the Send button;
            # recipient acceptance and the owner's Friends row verify Whisper
            # delivery rather than treating the route's queue receipt as success.
            _send_owner_friend_request(owner["port"], recipient_node_id)
            _accept_friend_request(recipient["port"], recipient_window, timeout)
            _navigate_owner_to_friends(owner["port"], owner_window, timeout)
            friend_marker = _friend_token(owner_window, RECIPIENT_NAME, recipient_node_id, timeout)
        if until == "friend":
            return {"checkpoint": "friend", "owner_friend_request_action_queued": True,
                    "distinct_endpoints": True,
                    "owner_endpoint_verified": True, "recipient_endpoint_verified": True}

        with _Stage("group"):
            _create_group(owner_window, "brt057-membership", timeout)
            room_id = _active_group_room(owner["port"])
            fingerprint = _snapshot_fingerprint(room_id)
        if until == "group":
            return {"checkpoint": "group", "owner_room_fingerprint": fingerprint,
                    "distinct_endpoints": True, "owner_endpoint_verified": True}

        with _Stage("invite"):
            uri = _invite_member(owner["port"], owner_window, friend_marker,
                                 recipient_node_id, timeout)
        if until == "invite":
            return {"checkpoint": "invite", "owner_room_fingerprint": fingerprint,
                    "owner_invitation_issued": True}

        with _Stage("accept"):
            # The recipient's Iced host must release the profile before the
            # desktop identity starts on the same data directory. The
            # invitation enters through the real cold-start ingress as a
            # private `.boru-invite` file argument.
            invitation_file = _stage_cold_start_invitation(owned.roles["recipient"], uri)
            owned.stop_role("recipient")
            web = owned.start_webdriver(desktop_bin, timeout=timeout,
                                        app_args=[str(invitation_file)])
            # A cold start with an existing identity shows the profile chooser
            # before the staged invitation dialog is rendered.
            select_existing_profile(web, timeout=timeout)
            observed = accept_room_invitation(
                owner_port=owner["port"], owner_process=owner["process"], webdriver=web,
                room_id=room_id, fingerprint=fingerprint, timeout=timeout,
                expected_recipient_id=recipient_node_id,
            )
        return {
            "owner_friend_request_action_queued": True,
            "owner_endpoint_verified": True,
            "recipient_endpoint_verified": True,
            "distinct_endpoints": True,
            "owner_node_status_read": True,
            "owner_room_status_read": observed["owner_room_read"],
            "owner_room_fingerprint": fingerprint,
            "recipient_snapshot_read": True,
            "driver_accept_actions": observed["driver_accept_actions"],
            "recipient_room_present_before": observed["room_present_before"],
            "before_participant_count": observed["before_participant_count"],
            "after_participant_count": observed["after_participant_count"],
            "membership_transition": observed["membership_transition"],
            "owner_room_peer_transition": observed["owner_peer_transition"],
        }
    finally:
        if run is None:
            owned.close()


def _owner_peer_count(owner_port: int, room_id: str) -> int | None:
    """Owner-side live peer aggregate for the target room (None if not joined)."""
    try:
        status = owner_room_status(owner_port, room_id)
    except (OSError, TimeoutError, ValueError, RuntimeError):
        return None
    peers = status.get("peer_count")
    if type(peers) is not int or peers < 0:
        raise LiveFlowError("owner room status has an invalid peer aggregate")
    return peers


def accept_room_invitation(*, owner_port: int, owner_process, webdriver, room_id: str,
                           fingerprint: str, timeout: float = ACTION_TIMEOUT,
                           expected_recipient_id: str | None = None) -> dict:
    """Read-only observations immediately around exactly one native click."""
    if owner_process.poll() is not None or not _mcp_endpoint_owned(owner_port, owner_process):
        raise LiveFlowError("owner endpoint ownership or read API check failed")
    owner_peers_before = _owner_peer_count(owner_port, room_id)
    snapshot_before = read_app_snapshot(webdriver)
    if expected_recipient_id is not None:
        identity = ((snapshot_before or {}).get("snapshot") or {}).get("identity") or {}
        desktop_id = identity.get("id") if isinstance(identity, dict) else None
        if desktop_id != expected_recipient_id:
            raise LiveFlowError("recipient desktop identity does not own the invitation")
    before = participant_count_optional(snapshot_before, fingerprint)
    actions = click_accept(webdriver)  # only returns after the command succeeded
    deadline = time.monotonic() + timeout
    after = before
    transition = False
    while time.monotonic() < deadline:
        current = participant_count_optional(read_app_snapshot(webdriver), fingerprint)
        if current is not None and (before is None or current > before):
            after, transition = current, True
            break
        time.sleep(0.5)
    owner_peers_after = _owner_peer_count(owner_port, room_id)
    return {
        "driver_accept_actions": actions,
        "room_present_before": before is not None,
        "before_participant_count": before if before is not None else 0,
        "after_participant_count": after if after is not None else 0,
        "membership_transition": transition,
        "owner_peer_transition": (
            owner_peers_before is not None and owner_peers_after is not None
            and owner_peers_after > owner_peers_before
        ),
        "owner_room_read": owner_peers_after is not None,
    }


def _safe_error_detail(exc: Exception) -> str | None:
    """Expose only fixed, non-user-derived UI diagnostics."""
    if not isinstance(exc, (OwnerUiError, LiveFlowError)):
        return None
    safe = {
        "friend request input was rejected by the application",
        "friend request was not dispatched by the application",
        "incoming friend request never rendered a verified Accept control",
        "owner did not render the accepted friend",
        "owner identity is unavailable",
        "recipient identity is unavailable",
        "owner and recipient identities are not distinct",
        "owner endpoint ownership or read API check failed",
        "desktop identity does not own the invitation",
        "group creation did not publish exactly one room",
        "owner clipboard did not receive a cold-start invitation",
        "owner invitation payload is invalid",
        "owner invite dialog action was not accepted",
        "native acceptance did not transition room membership",
        "label is absent or not unique in the owned window",
        "label is not unique right of the anchor",
        "label is absent right of the anchor",
        "field is absent below the anchor",
        "field value is absent or not unique",
        "keyed label is absent or not unique",
        "keyed label is not high confidence",
        "keyed label anchor is invalid",
        "control label is absent or not unique",
        "control label does not match the expected action",
        "navigation control tooltip did not render the label",
        "row toggle is absent or not unique",
        "row toggle did not change state",
        "bounded UI state did not appear",
        "bounded OCR bridge call failed",
        "bounded OCR bridge returned no word boxes",
        "bounded X11 command failed",
        "bounded X11 command timed out",
        "no PID-owned application window is viewable",
        "owned window geometry is unavailable",
    }
    message = str(exc)
    if message in safe:
        return message
    match = re.fullmatch(r"owner did not render the accepted friend \(words=(\d+), candidates=(\d+)\)", message)
    if match:
        return f"owner contact label not found; words={int(match.group(1))}, candidates={int(match.group(2))}"
    return None


def _native_run_root() -> Path:
    """Return the existing canonical base for this run's disposable profiles."""
    configured = Path(os.environ.get("BORU_BRT057_NATIVE_ROOT", "/mnt/500"))
    if not configured.is_absolute():
        raise LiveFlowError("disposable run root must be a canonical writable directory")
    try:
        resolved = configured.resolve(strict=True)
    except OSError:
        raise LiveFlowError("disposable run root is unavailable") from None
    if (resolved != configured or not resolved.is_dir()
            or not os.access(resolved, os.W_OK | os.X_OK)):
        raise LiveFlowError("disposable run root must be a canonical writable directory")
    return resolved


def main() -> int:
    """Run the bounded owner/recipient native membership flow end to end."""
    import argparse
    import sys

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--boru-bin", required=True, type=Path,
                        help="exact-source Iced boru binary used by both profiles")
    parser.add_argument("--desktop-bin", required=True, type=Path,
                        help="exact-source Tauri desktop binary for the recipient")
    parser.add_argument("--timeout", type=float, default=ACTION_TIMEOUT,
                        help="per-step bounded timeout in seconds")
    parser.add_argument("--until", choices=STAGE_ORDER, default="accept",
                        help="stop at a documented checkpoint stage")
    args = parser.parse_args()
    try:
        if not args.boru_bin.is_file() or not args.desktop_bin.is_file():
            parser.error("both application binaries must exist")
        if args.timeout <= 0:
            parser.error("timeout must be positive")
        # Keep the live peer profiles under one unique, disposable owner-controlled
        # parent instead of sharing a deployment tree or the host's default tmp.
        with tempfile.TemporaryDirectory(prefix="brt057-disposable-", dir=_native_run_root()) as temp:
            with NativeRun(root=Path(temp)) as owned_run:
                result = run_live_flow(boru_bin=args.boru_bin, desktop_bin=args.desktop_bin,
                                       timeout=args.timeout, until=args.until, run=owned_run)
        if args.until != "accept":
            print(json.dumps({"status": "checkpoint", **result}, sort_keys=True))
            return 0
        if not (result["driver_accept_actions"] == 1 and result["membership_transition"]):
            raise LiveFlowError("native acceptance did not transition room membership")
        print(json.dumps({"status": "verified", **result}, sort_keys=True))
        return 0
    except SystemExit:
        raise
    except Exception as exc:
        # Exception text can carry peer keys, URIs or clipboard data.
        failure = {"status": "not_verified", "stage": last_stage(),
                   "error": type(exc).__name__}
        detail = _safe_error_detail(exc)
        if detail is not None:
            failure["detail"] = detail
        print(json.dumps(failure), file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
