#!/usr/bin/env python3
"""Read-only snapshots around a real WebDriver invitation acceptance click."""
from __future__ import annotations

import hashlib
import time


def room_fingerprint(room_id: str) -> str:
    if not isinstance(room_id, str) or not room_id:
        raise ValueError("room identity unavailable")
    return hashlib.sha256(room_id.encode("utf-8")).hexdigest()[:12]


def participant_count(snapshot: object, target_fingerprint: str) -> int:
    """Return one room's live participant aggregate, never its private ID."""
    app = snapshot.get("snapshot") if isinstance(snapshot, dict) else None
    rooms = app.get("rooms") if isinstance(app, dict) else None
    if not isinstance(rooms, list):
        raise ValueError("application snapshot unavailable")
    matches = []
    for room in rooms:
        if not isinstance(room, dict):
            continue
        count = room.get("participant_count")
        if count is None:
            continue
        if type(count) is not int or count < 0:
            raise ValueError("invalid participant aggregate")
        room_id = room.get("id")
        if isinstance(room_id, str) and room_fingerprint(room_id) == target_fingerprint:
            matches.append(count)
    if len(matches) != 1:
        raise ValueError("target room missing or ambiguous")
    return matches[0]


def participant_count_optional(snapshot: object, target_fingerprint: str) -> int | None:
    """Return the target room's live aggregate, or ``None`` if not joined.

    A room absent from the snapshot means this identity is not a member of it;
    that is reported as absence rather than as a fabricated count.
    """
    app = snapshot.get("snapshot") if isinstance(snapshot, dict) else None
    rooms = app.get("rooms") if isinstance(app, dict) else None
    if not isinstance(rooms, list):
        raise ValueError("application snapshot unavailable")
    matches = []
    for room in rooms:
        if not isinstance(room, dict):
            continue
        room_id = room.get("id")
        if isinstance(room_id, str) and room_fingerprint(room_id) == target_fingerprint:
            count = room.get("participant_count")
            if count is None:
                matches.append(None)
                continue
            if type(count) is not int or count < 0:
                raise ValueError("invalid participant aggregate")
            matches.append(count)
    if not matches:
        return None
    if len(matches) != 1:
        raise ValueError("target room ambiguous")
    return matches[0]


def read_app_snapshot(webdriver) -> dict:
    """Call the registered read-only Tauri command; return its response internally."""
    return webdriver.execute_async_script(
        "const done=arguments[0];"
        "const api=window.__TAURI__?.core?.invoke || window.__TAURI_INTERNALS__?.invoke;"
        "if(!api){done(null);return;}"
        "api('get_app_snapshot').then(done).catch(()=>done(null));"
    )


def select_existing_profile(webdriver, timeout: float = 30.0) -> int:
    """Open the disposable profile on the desktop identity screen if shown.

    A cold start with an existing identity renders the "Choose a profile"
    screen first; opening the profile is the app's own UI step that reveals
    the staged invitation dialog. Returns 1 when a profile was opened and 0
    when the workspace (and staged dialog) was already active.
    """
    from selenium.webdriver.common.by import By

    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        profile_buttons = webdriver.find_elements(
            By.XPATH, "//button[normalize-space()='Open profile']")
        if profile_buttons:
            profile_buttons[0].click()
            return 1
        if webdriver.find_elements(
                By.XPATH, "//button[normalize-space()='Accept invitation']"):
            return 0
        time.sleep(0.25)
    raise TimeoutError("desktop identity screen never rendered a profile control")


def click_accept(webdriver) -> int:
    """Return one driver action only after the actual native button click succeeds."""
    from selenium.webdriver.common.by import By

    button = webdriver.find_element(By.XPATH, "//button[normalize-space()='Accept invitation']")
    button.click()
    return 1


def observe_accept(webdriver, target_room_fingerprint: str) -> dict:
    """Capture redacted live counts immediately around one real UI click."""
    before = participant_count(read_app_snapshot(webdriver), target_room_fingerprint)
    actions = click_accept(webdriver)
    after = participant_count(read_app_snapshot(webdriver), target_room_fingerprint)
    return {
        "driver_accept_actions": actions,
        "before_participant_count": before,
        "after_participant_count": after,
        "membership_transition": after > before,
    }
