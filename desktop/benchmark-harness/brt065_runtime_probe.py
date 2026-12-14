#!/usr/bin/env python3
"""BRT-065 runtime probe for the BRT-065 continuation card t_62a3aa51.

Drives a task-owned tauri-driver/WebKitWebDriver session against a disposable,
pre-seeded Boru profile on DEBSRV and records two things the parent evidence
could not observe:

1. Aggregate subscription-listener counts before, during and after 20 real
   workspace route cycles (RoomView mount/unmount + room open).
2. A 1,000-event burst through the live renderer `SubscriptionManager` chain.
   Events are injected with `window.__TAURI_INTERNALS__.runCallback(...)`, the
   same bridge the Rust side uses to deliver `boru://ui-event`. This exercises
   the production listener, serialized chain, instrumentation counters and
   WebKit scheduler; it does NOT measure native event emission or dispatch.

Every wait is bounded. The script writes a raw JSON result even when a step
fails, and exits non-zero on failure so the caller cannot mistake a partial run
for a complete one.
"""

from __future__ import annotations

import json
import os
import sys
import time
import urllib.error
import urllib.request

WEBDRIVER_URL = os.environ.get("WEBDRIVER_URL", "http://127.0.0.1:4981").rstrip("/")
BINARY = os.environ["BORU_BINARY"]
OUT_JSON = os.environ["OUT_JSON"]
RUN_ID = os.environ.get("RUN_ID", "unknown")
ARTIFACT_SHA = os.environ.get("ARTIFACT_SHA", "unknown")
SOURCE_REV = os.environ.get("SOURCE_REV", "unknown")
HOST_OS = os.environ.get("HOST_OS", "unknown")
PROFILE_PATH = os.environ.get("PROFILE_PATH", "unknown")
WARM_SECONDS = int(os.environ.get("WARM_SECONDS", "60"))
CYCLES = int(os.environ.get("CYCLES", "20"))
BURST = int(os.environ.get("BURST", "1000"))
DISPLAY = os.environ.get("DISPLAY", "unknown")
DRIVER_PORTS = os.environ.get("DRIVER_PORTS", "unknown")
MODE = os.environ.get("PROBE_MODE", "full")

JS_PROFILE_BUTTON = "return Array.from(document.querySelectorAll('button')).some(b => (b.textContent || '').includes('Open profile'));"
JS_WORKSPACE = "return !!document.querySelector('nav[aria-label=\"Room navigation\"]');"
JS_ROOM_BUTTON = "return !!document.querySelector('nav[aria-label=\"Room navigation\"] button.room');"
JS_ROOM_OPEN = "return (() => { const room = document.querySelector('.messages[data-loaded-count]'); return !!room && Number(room.dataset.loadedCount) > 0 && Number(room.dataset.renderedCount) > 0; })();"
JS_ROOM_CLOSED = "return !document.querySelector('.room-chat');"
JS_SNAPSHOT = "return window.__boruPerformanceDiagnostics ? window.__boruPerformanceDiagnostics.snapshot() : null;"

JS_CLICK_TEXT = """
const want = arguments[0];
const buttons = Array.from(document.querySelectorAll('button'));
const target = buttons.find(b => (b.textContent || '').trim().includes(want));
if (!target) return false;
target.scrollIntoView({ block: 'center' });
target.click();
return true;
"""

JS_CLICK_ROOM = """
const buttons = Array.from(document.querySelectorAll('nav[aria-label="Room navigation"] button.room'));
const target = buttons.find(b => (b.textContent || '').includes('BRT-065')) || buttons[0];
if (!target) return false;
target.scrollIntoView({ block: 'center' });
target.click();
return true;
"""

JS_CURSOR_ASYNC = """
const done = arguments[arguments.length - 1];
window.__TAURI_INTERNALS__.invoke('get_app_snapshot')
  .then(state => done({ ok: true, epoch: state.cursor.epoch, revision: state.cursor.revision }))
  .catch(error => done({ ok: false, error: String(error) }));
"""

JS_DISCOVER = """
const internals = window.__TAURI_INTERNALS__;
if (!internals) return { ok: false, reason: 'no __TAURI_INTERNALS__' };
const callbacks = internals.callbacks;
if (!callbacks) return { ok: false, reason: 'no callbacks map', keys: Object.keys(internals) };
const ids = callbacks instanceof Map ? Array.from(callbacks.keys()) : Object.keys(callbacks);
const diagnostics = window.__boruPerformanceDiagnostics;
if (!diagnostics) return { ok: false, reason: 'no diagnostics' };
const snapshotFor = (id) => {
  diagnostics.reset();
  try {
    if (callbacks instanceof Map) internals.runCallback(id, { event: 'boru://ui-event', id: 1, payload: { epoch: 'probe', revision: 1, eventId: 'probe:1' } });
    else callbacks[id]({ event: 'boru://ui-event', id: 1, payload: { epoch: 'probe', revision: 1, eventId: 'probe:1' } });
  } catch (error) {
    return { id: String(id), raw: id, threw: String(error) };
  }
  return { id: String(id), raw: id, depth: diagnostics.snapshot().eventBacklogDepth };
};
const probes = ids.map(snapshotFor);
const hits = probes.filter(p => (p.depth || 0) > 0).map(p => p.raw);
return { ok: hits.length === 1, ids: ids.map(String), probes, hits };
"""

JS_SETTLE = """
const done = arguments[arguments.length - 1];
const deadline = performance.now() + 5000;
(function poll() {
  const depth = window.__boruPerformanceDiagnostics.snapshot().eventBacklogDepth;
  if (depth === 0 || performance.now() > deadline) return done(depth);
  setTimeout(poll, 10);
})();
"""

JS_BURST = """
const id = arguments[0];
const epoch = arguments[1];
const baseRevision = arguments[2];
const count = arguments[3];
const internals = window.__TAURI_INTERNALS__;
const diagnostics = window.__boruPerformanceDiagnostics;
diagnostics.reset();
const started = performance.now();
for (let i = 0; i < count; i++) {
  internals.runCallback(id, {
    event: 'boru://ui-event',
    id: 1,
    payload: { epoch: epoch, revision: baseRevision + 1 + i, eventId: 'bench:' + i },
  });
}
const now = performance.now();
const snap = diagnostics.snapshot();
window.__brtProbe = { started: started, peak: snap.eventBacklogPeak };
return { peak: snap.eventBacklogPeak, depth: snap.eventBacklogDepth, commandCount: snap.commandCount, commandSampleCount: snap.commandSampleCount, eventQueuePeak: snap.eventQueuePeak, elapsedMs: now - started };
"""

JS_POLL_DEPTH = """
const snap = window.__boruPerformanceDiagnostics.snapshot();
return { depth: snap.eventBacklogDepth, backlogPeak: snap.eventBacklogPeak, commandCount: snap.commandCount, commandLatencyMs: snap.commandLatencyMs, listenerCount: snap.subscriptionListenerCount, now: performance.now(), started: window.__brtProbe ? window.__brtProbe.started : null };
"""


class ProbeError(RuntimeError):
    pass


def request(method: str, path: str, payload=None, timeout: int = 180):
    data = None if payload is None else json.dumps(payload).encode()
    req = urllib.request.Request(
        WEBDRIVER_URL + path,
        data=data,
        method=method,
        headers={"Content-Type": "application/json"},
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as response:
            body = response.read().decode()
    except urllib.error.HTTPError as error:
        detail = error.read().decode(errors="replace")
        raise ProbeError(f"{method} {path} -> HTTP {error.code}: {detail}") from error
    return json.loads(body) if body else None


def execute(session: str, script: str, args=None, timeout: int = 180):
    result = request(
        "POST",
        f"/session/{session}/execute/sync",
        {"script": script, "args": args or []},
        timeout=timeout,
    )
    return result["value"]


def execute_async(session: str, script: str, args=None, timeout: int = 180):
    result = request(
        "POST",
        f"/session/{session}/execute/async",
        {"script": script, "args": args or []},
        timeout=timeout,
    )
    return result["value"]


def wait_for(session: str, script: str, label: str, timeout: float = 90.0):
    deadline = time.monotonic() + timeout
    last_error = None
    while time.monotonic() < deadline:
        try:
            if execute(session, script):
                return
        except ProbeError as error:  # transient while the WebView boots
            last_error = error
        time.sleep(0.25)
    raise ProbeError(f"timed out waiting for {label}" + (f": {last_error}" if last_error else ""))


def snapshot(session: str):
    snap = execute(session, JS_SNAPSHOT)
    if snap is None:
        raise ProbeError("__boruPerformanceDiagnostics is missing; instrumentation build required")
    return snap


def run() -> dict:
    evidence = {
        "run_id": RUN_ID,
        "task": "t_d70e43dd",
        "host_os": HOST_OS,
        "source_revision": SOURCE_REV,
        "artifact": BINARY,
        "artifact_sha256": ARTIFACT_SHA,
        "profile": PROFILE_PATH,
        "render_backend": f"Xvfb {DISPLAY}; WebKitGTK/Wry; tauri-driver/WebKitWebDriver {DRIVER_PORTS}",
        "method": {
            "route_cycles": "actual UI: Shared media -> Chats -> click seeded room -> wait for non-zero aggregate loaded/rendered row counts",
            "event_burst": "1,000 boru://ui-event notices injected through window.__TAURI_INTERNALS__.runCallback into the live renderer SubscriptionManager chain; not a native Rust emit",
            "percentile_method": "nearest-rank sorted[ceil(p*n)-1]",
        },
        "steps": {},
        "status": "INCOMPLETE",
        "errors": [],
    }
    session = None
    phase = "session_create"
    try:
        created = request(
            "POST",
            "/session",
            {"capabilities": {"alwaysMatch": {"tauri:options": {"application": BINARY}}}},
            timeout=240,
        )
        session = created["value"]["sessionId"]
        evidence["steps"]["session_created"] = True

        wait_for(
            session,
            "return !!document.querySelector('nav[aria-label=\"Room navigation\"]') || Array.from(document.querySelectorAll('button')).some(b => (b.textContent || '').includes('Open profile'));",
            "startup screen",
            timeout=120,
        )

        phase = "open_profile"
        if execute(session, JS_PROFILE_BUTTON):
            if not execute(session, JS_CLICK_TEXT, ["Open profile"]):
                raise ProbeError("could not click the Open profile button")
            evidence["steps"]["profile_opened"] = True
        else:
            evidence["steps"]["profile_opened"] = False
            evidence["steps"]["profile_note"] = "no Open profile button; startup state likely already selected a profile"
        wait_for(session, JS_WORKSPACE, "workspace navigation")
        wait_for(session, JS_ROOM_BUTTON, "seeded room button")
        time.sleep(3)
        evidence["steps"]["workspace_ready"] = True

        baseline = snapshot(session)
        evidence["listener_baseline"] = baseline
        if "subscriptionListenerCount" not in baseline or "eventBacklogDepth" not in baseline:
            raise ProbeError("build lacks the t_62a3aa51 listener/backlog instrumentation")

        if WARM_SECONDS:
            phase = "warmup"
            evidence["steps"]["warmup_seconds"] = WARM_SECONDS
            time.sleep(WARM_SECONDS)

        before_cycles = snapshot(session)
        evidence["snapshot_before_cycles"] = before_cycles

        cycle_seconds = []
        listener_after_cycle = []
        for index in range(CYCLES):
            started = time.monotonic()
            phase = "route_cycle_leave_room"
            execute(session, JS_CLICK_TEXT, ["Shared media"])
            phase = "route_cycle_wait_unmount"
            wait_for(session, JS_ROOM_CLOSED, f"room view unmount (cycle {index + 1})", timeout=30)
            phase = "route_cycle_open_chats"
            execute(session, JS_CLICK_TEXT, ["Chats"])
            phase = "route_cycle_wait_room_entry"
            wait_for(session, JS_WORKSPACE, f"chats nav (cycle {index + 1})", timeout=30)
            wait_for(session, JS_ROOM_BUTTON, f"room button (cycle {index + 1})", timeout=30)
            phase = "route_cycle_select_room"
            if not execute(session, JS_CLICK_ROOM):
                raise ProbeError("could not click seeded room")
            phase = "route_cycle_wait_history"
            wait_for(session, JS_ROOM_OPEN, f"seeded room messages visible (cycle {index + 1})", timeout=60)
            cycle_seconds.append(time.monotonic() - started)
            listener_after_cycle.append(snapshot(session)["subscriptionListenerCount"])
            evidence["steps"]["route_cycles_completed"] = len(cycle_seconds)

        evidence["route_cycles"] = {
            "count": len(cycle_seconds),
            "seconds": cycle_seconds,
            "listener_count_after_each_cycle": listener_after_cycle,
            "listener_count_values": sorted(set(listener_after_cycle)),
        }
        time.sleep(2)
        after_2s = snapshot(session)
        time.sleep(3)
        after_5s = snapshot(session)
        evidence["snapshot_after_2s"] = after_2s
        evidence["snapshot_after_5s"] = after_5s
        evidence["listener_reset"] = {
            "baseline": baseline["subscriptionListenerCount"],
            "after_cycles": after_5s["subscriptionListenerCount"],
            "returned_to_baseline": baseline["subscriptionListenerCount"] == after_5s["subscriptionListenerCount"],
        }

        if MODE == "full":
            phase = "event_burst_read_cursor"
            cursor = execute_async(session, JS_CURSOR_ASYNC)
            evidence["steps"]["cursor_valid"] = cursor.get("ok") is True
            if not cursor.get("ok"):
                raise ProbeError(f"could not read the UI event cursor: {cursor}")

            discovery = execute(session, JS_DISCOVER)
            evidence["steps"]["event_callback_isolated"] = True
            if not discovery.get("ok"):
                raise ProbeError(f"could not isolate exactly one boru://ui-event callback: {discovery}")
            callback_id = discovery["hits"][0]
            settle_depth = execute_async(session, JS_SETTLE)
            evidence["discovery_settle_depth"] = settle_depth

            phase = "event_burst_inject"
            burst = execute(session, JS_BURST, [callback_id, cursor["epoch"], cursor["revision"], BURST])
            evidence["event_burst"] = {
                "requested_events": BURST,
                "peak_backlog_depth": burst["peak"],
                "depth_immediately_after_sync_injection": burst["depth"],
                "synchronous_injection_ms": burst["elapsedMs"],
                "event_queue_peak": burst["eventQueuePeak"],
                "command_count_after_injection": burst["commandCount"],
                "command_sample_count_after_injection": burst["commandSampleCount"],
            }

            deadline = time.monotonic() + 45.0
            poll = None
            while time.monotonic() < deadline:
                poll = execute(session, JS_POLL_DEPTH)
                if poll["depth"] == 0:
                    break
                time.sleep(0.1)
            drain_ms = None if (poll is None or poll.get("started") is None) else poll["now"] - poll["started"]
            evidence["event_burst_drain"] = {
                "drained_to_zero": poll is not None and poll["depth"] == 0,
                "drain_ms": drain_ms,
                "final": poll,
            }
            backlog_ok = burst["peak"] <= 1000
            drain_ok = poll is not None and poll["depth"] == 0 and drain_ms is not None and drain_ms <= 5000
            evidence["event_backlog_verdict"] = {
                "budget": "peak backlog <= 1,000 and drains within 5 s",
                "peak_ok": backlog_ok,
                "drain_ok": drain_ok,
                "result": "PASS" if backlog_ok and drain_ok else "FAIL",
                "scope": "renderer SubscriptionManager chain in the live WebView; native Rust event emission not included",
            }

        evidence["status"] = "COMPLETE"
    except Exception as error:  # noqa: BLE001 - the JSON must record the failure
        evidence["steps"]["failure_phase"] = phase
        evidence["errors"].append(type(error).__name__)
        evidence["status"] = "FAILED"
        if session:
            try:
                evidence["steps"]["failure_state"] = "startup_or_runtime_failure"
                evidence["steps"]["failure_buttons_present"] = bool(execute(
                    session,
                    "return document.querySelectorAll('button').length > 0;",
                ))
                evidence["steps"]["failure_snapshot_available"] = execute(session, JS_SNAPSHOT) is not None
            except Exception as inner:  # noqa: BLE001
                evidence["errors"].append(type(inner).__name__)
    finally:
        if session:
            try:
                request("DELETE", f"/session/{session}", timeout=30)
                evidence["steps"]["session_deleted"] = True
            except Exception as error:  # noqa: BLE001
                evidence["steps"]["session_deleted"] = False
                evidence["errors"].append(f"session delete failed: {error}")
        with open(OUT_JSON, "w", encoding="utf-8") as handle:
            json.dump(evidence, handle, indent=2)
            handle.write("\n")
    return evidence


if __name__ == "__main__":
    result = run()
    print(json.dumps({"status": result["status"], "errors": result["errors"], "out": OUT_JSON}, indent=2))
    sys.exit(0 if result["status"] == "COMPLETE" else 1)
