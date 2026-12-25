import io
import json
import os
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

from scripts.e2e import brt057_native_coordinator as coordinator
from scripts.e2e.brt057_owner_ui import OwnerUiError


class FakeProcess:
    pid = 4242

    def __init__(self, pid=4242, poll_result=None):
        self.pid = pid
        self.poll_result = poll_result
        self.wait_calls = []

    def poll(self):
        return self.poll_result

    def wait(self, timeout=None):
        self.wait_calls.append(timeout)
        return 0


class FakeWindow:
    """Records owner-UI actions; serves one prepared clipboard value."""

    def __init__(self, role, actions, clipboard="", filled=None, labels=None):
        self.role = role
        self.actions = actions
        self.clipboard_value = clipboard
        self.filled = filled or {}
        self.labels = labels or {}
        self.pane_words = []
        self.clicked = False

    def wait_for(self, label, timeout=30.0):
        self.actions.append((self.role, "wait", label))
        return (1, 1)

    def wait_for_token(self, token, timeout=30.0):
        self.actions.append((self.role, "wait_token", token))
        return (1, 1)

    def wait_field_value(self, label_box, token, timeout=30.0):
        self.actions.append((self.role, "wait_field", tuple(label_box), token))
        return (1, 1)

    def click_label(self, label):
        self.actions.append((self.role, "click", label))
        return (1, 1)

    def click_token(self, token):
        self.actions.append((self.role, "click_token", token))
        return (1, 1)

    def wait_left_pane(self, label, timeout=30.0):
        self.actions.append((self.role, "wait_pane", label))
        return (1, 1)

    def click_left_pane(self, label):
        self.actions.append((self.role, "pane_click", label))
        return (1, 1)

    def find_box(self, label, threshold=None):
        self.actions.append((self.role, "find_box", label))
        return (1, 1, 2, 2)

    def find_box_region(self, label, *, offset=(0, 0), size=None, threshold=None):
        self.actions.append((self.role, "find_box_region", label, offset, size))
        return (1, 1, 2, 2)

    def find_keyed_label(self, expected, *, offset=(0, 0), size=None):
        self.actions.append((self.role, "keyed_label", expected, offset, size))
        return (1, 1, 2, 2)

    def geometry(self):
        return ("window", (0, 0, 1280, 900))

    def click_left_of_box(self, box, label, threshold=None):
        self.actions.append((self.role, "click_left_box", tuple(box), label))
        return (1, 1)

    def filled_rectangles(self, *, offset=(0, 0), size=None, kind="green", **kwargs):
        self.actions.append((self.role, "filled", kind))
        if kind == "green" and self.clicked:
            return []
        return self.filled.get(kind, [])

    def click_row_toggle(self, label_box, *, reach=200):
        self.actions.append((self.role, "toggle", tuple(label_box), reach))
        self.clicked = True
        return (700, 55)

    def words(self, *, offset=(0, 0), size=None, scales=(3.0,), psm="6", threshold=None):
        self.actions.append((self.role, "words", tuple(offset)))
        return self.pane_words

    def read_rect_label(self, rectangle, *, threshold=None, expected=None):
        self.actions.append((self.role, "label", tuple(rectangle)))
        text = self.labels[rectangle]
        if expected is not None and text.casefold() != expected.casefold():
            raise OwnerUiError("control label does not match the expected action")
        return text

    def click_right_of_box(self, box, label, threshold=None):
        self.actions.append((self.role, "click_right_box", tuple(box), label))
        return (1, 1)

    def click_left_of(self, anchor, label, threshold=None):
        self.actions.append((self.role, "click_left", anchor, label))
        return (1, 1)

    def click_box(self, box):
        self.actions.append((self.role, "click_box", tuple(box)))
        return (1, 1)

    def click(self, x, y):
        self.actions.append((self.role, "click_xy", x, y))
        self.clicked = True

    def click_right_of(self, anchor, label):
        self.actions.append((self.role, "click_right", anchor, label))
        return (1, 1)

    def click_below_box(self, box, token):
        self.actions.append((self.role, "click_below_box", tuple(box), token))
        return (1, 1)

    def click_dialog_action(self, label, threshold=None):
        self.actions.append((self.role, "dialog_action", label))
        return (1, 1)

    def click_dialog_action_band(self, label, *, anchor="Cancel", threshold=None):
        self.actions.append((self.role, "dialog_action_band", label))
        return (1, 1)

    def click_rail_tooltip(self, label, timeout=30.0):
        self.actions.append((self.role, "rail", label))
        return (31, 107)

    def type_text(self, text):
        self.actions.append((self.role, "type", text))

    def clipboard(self):
        return self.clipboard_value

    def find_token(self, token):
        # The placeholder returns only after the app clears a dispatched request.
        if token in ("peerpublickey", "egteamsync", "groupname", "brtowner"):
            return (1, 1)
        raise __import__("scripts.e2e.brt057_owner_ui", fromlist=["OwnerUiError"]).OwnerUiError("absent")


class NativeRunLifecycleTests(unittest.TestCase):
    def _run(self, tmp_path):
        root = tmp_path / "run"
        root.mkdir(mode=0o700)
        run = coordinator.NativeRun(root=root)
        self.addCleanup(lambda: run.close() if not run.closed else None)
        return run

    def test_role_allocations_are_unique_and_environment_roots_isolated(self):
        with __import__("tempfile").TemporaryDirectory() as temp:
            run = self._run(Path(temp))
            spawned = []
            def popen(argv, **kwargs):
                proc = FakeProcess(pid=4242 + len(spawned))
                spawned.append((argv, kwargs, proc))
                return proc
            with mock.patch.object(coordinator.shutil, "which", side_effect=lambda name: None), \
                 mock.patch.object(coordinator.subprocess, "Popen", side_effect=popen), \
                 mock.patch.object(coordinator, "_wait_until", return_value=True):
                first = run.launch("owner", ["boru"])
                second = run.launch("recipient", ["boru"])
            self.assertNotEqual(first["display"], second["display"])
            self.assertNotEqual(first["port"], second["port"])
            self.assertNotEqual(first["profile"], second["profile"])
            for key in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME",
                        "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
                self.assertNotEqual(first["env"][key], second["env"][key])
                self.assertTrue(Path(first["env"][key]).is_dir())

    def test_disposable_owner_fixture_is_canonical_private_and_opt_in_is_owner_only(self):
        # Use a unique task-owned parent; never inspect or reuse deployment data.
        with tempfile.TemporaryDirectory(prefix="brt057-disposable-", dir="/mnt/500") as temp:
            parent = Path(temp)
            self.assertEqual(parent.resolve(strict=True), parent)
            self.assertEqual(parent.stat().st_uid, os.getuid())
            run = coordinator.NativeRun(root=parent)
            self.addCleanup(lambda: run.close() if not run.closed else None)
            spawned = []

            def popen(argv, **kwargs):
                # NativeRun calls this once for Xvfb and once for the app.
                if "--data-dir" in argv:
                    profile = Path(argv[argv.index("--data-dir") + 1])
                    self.assertEqual(profile.resolve(strict=True), profile)
                    self.assertEqual(profile.stat().st_uid, os.getuid())
                    for path in (profile, *profile.parents):
                        self.assertFalse(path.is_symlink())
                    self.assertEqual(list(profile.iterdir()), [])
                proc = FakeProcess(pid=4242 + len(spawned))
                spawned.append((argv, kwargs, proc))
                return proc

            with (mock.patch.object(coordinator.shutil, "which", side_effect=lambda name: None),
                  mock.patch.object(coordinator.subprocess, "Popen", side_effect=popen),
                  mock.patch.object(coordinator, "_wait_until", return_value=True)):
                owner = run.launch("owner", ["/bin/boru", "--enable-gui-test-actions"])
                recipient = run.launch("recipient", ["/bin/boru"])

            self.assertEqual(owner["profile"].resolve(strict=True), owner["profile"])
            self.assertEqual(owner["profile"].stat().st_uid, os.getuid())
            self.assertEqual(list(owner["profile"].iterdir()), [])
            owner_argv = next(argv for argv, _kwargs, _proc in spawned if "--data-dir" in argv
                              and owner["profile"].as_posix() in argv)
            recipient_argv = next(argv for argv, _kwargs, _proc in spawned if "--data-dir" in argv
                                  and recipient["profile"].as_posix() in argv)
            self.assertIn("--enable-gui-test-actions", owner_argv)
            self.assertNotIn("--enable-gui-test-actions", recipient_argv)
            self.assertNotEqual(owner["profile"], recipient["profile"])

    def test_recipient_desktop_shares_the_iced_profile_identity(self):
        with __import__("tempfile").TemporaryDirectory() as temp:
            run = self._run(Path(temp))
            with mock.patch.object(coordinator.shutil, "which", side_effect=lambda name: None), \
                 mock.patch.object(coordinator.subprocess, "Popen",
                                   side_effect=lambda argv, **kwargs: FakeProcess()), \
                 mock.patch.object(coordinator, "_wait_until", return_value=True):
                record = run.launch("recipient", ["/bin/boru"], shared_desktop_data=True)
            self.assertEqual(record["profile"].name, coordinator.DESKTOP_DATA_SUBDIR)
            self.assertEqual(Path(record["env"]["XDG_DATA_HOME"]) / coordinator.DESKTOP_DATA_SUBDIR,
                             record["profile"])
            self.assertEqual(record["env"]["BORU_DATA_DIR"], str(record["profile"]))

    def test_native_run_root_uses_only_an_existing_canonical_absolute_directory(self):
        with tempfile.TemporaryDirectory() as temp:
            expected = Path(temp)
            with mock.patch.dict(os.environ, {"BORU_BRT057_NATIVE_ROOT": str(expected)}):
                self.assertEqual(coordinator._native_run_root(), expected)
            with mock.patch.dict(os.environ, {"BORU_BRT057_NATIVE_ROOT": "relative/path"}):
                with self.assertRaisesRegex(coordinator.LiveFlowError, "canonical writable directory"):
                    coordinator._native_run_root()
            missing = expected / "missing"
            with mock.patch.dict(os.environ, {"BORU_BRT057_NATIVE_ROOT": str(missing)}):
                with self.assertRaisesRegex(coordinator.LiveFlowError, "root is unavailable"):
                    coordinator._native_run_root()

    def test_launch_records_owned_xvfb_and_app_argv(self):
        with __import__("tempfile").TemporaryDirectory() as temp:
            run = self._run(Path(temp))
            spawned = []
            def popen(argv, **kwargs):
                proc = FakeProcess(pid=4242 + len(spawned))
                spawned.append((argv, kwargs, proc))
                return proc
            with mock.patch.object(coordinator.shutil, "which", side_effect=lambda name: None), \
                 mock.patch.object(coordinator.subprocess, "Popen", side_effect=popen), \
                 mock.patch.object(coordinator, "_wait_until", return_value=True):
                record = run.launch("owner", ["/bin/boru", "--name", "test"])
            self.assertGreaterEqual(len(spawned), 2)
            self.assertIn(record["xvfb"], run.procs)
            self.assertIn(record["process"], run.procs)
            self.assertEqual(spawned[0][0][1], record["display"])
            self.assertIn("--data-dir", spawned[-1][0])
            self.assertEqual(spawned[-1][1]["env"]["DISPLAY"], record["display"])
            self.assertEqual(spawned[-1][1]["start_new_session"], True)

    def test_readiness_fails_closed_for_dead_or_unowned_process_and_bad_reads(self):
        item = {"process": FakeProcess(poll_result=1), "desktop": False, "port": 1234}
        with mock.patch.object(coordinator, "_owns_listening_socket", return_value=True), \
             mock.patch.object(coordinator, "_mcp_result") as read:
            self.assertFalse(coordinator._mcp_endpoint_owned(1234, item["process"]))
            read.assert_not_called()
        item["process"] = FakeProcess()
        with mock.patch.object(coordinator, "_owns_listening_socket", return_value=False), \
             mock.patch.object(coordinator, "_mcp_result") as read:
            self.assertFalse(coordinator._mcp_endpoint_owned(1234, item["process"]))
            read.assert_not_called()
        with mock.patch.object(coordinator, "_owns_listening_socket", return_value=True), \
             mock.patch.object(coordinator, "_mcp_result", side_effect=OSError("offline")):
            self.assertFalse(coordinator._mcp_endpoint_owned(1234, item["process"]))

    def test_cleanup_escalates_term_to_kill_after_bounded_wait(self):
        proc = FakeProcess()
        with mock.patch.object(coordinator.os, "killpg") as killpg:
            def wait(*, timeout):
                if len(proc.wait_calls) == 0:
                    proc.wait_calls.append(timeout)
                    raise coordinator.subprocess.TimeoutExpired("owned", timeout)
                proc.wait_calls.append(timeout)
                return 0
            proc.wait = wait
            coordinator._stop_group(proc, timeout=0.25)
        self.assertEqual([call.args for call in killpg.call_args_list],
                         [(proc.pid, coordinator.signal.SIGTERM), (proc.pid, coordinator.signal.SIGKILL)])
        self.assertEqual(proc.wait_calls, [0.25, 0.25])

    def test_close_removes_root_even_when_owned_process_will_not_stop(self):
        with __import__("tempfile").TemporaryDirectory() as temp:
            run = self._run(Path(temp))
            run.procs.append(FakeProcess())
            with mock.patch.object(coordinator, "_stop_group", side_effect=TimeoutError("stuck")):
                with self.assertRaises(TimeoutError):
                    run.close()
            self.assertFalse(run.root.exists())

    def test_context_cleanup_runs_after_success_and_exception(self):
        for failing in (False, True):
            with __import__("tempfile").TemporaryDirectory() as temp:
                root = Path(temp)
                with coordinator.NativeRun(root=root) as run:
                    run_root = run.root
                    if failing:
                        with self.assertRaisesRegex(ValueError, "body"):
                            raise ValueError("body")
                self.assertFalse(run_root.exists())


class FakeRun:
    def __init__(self, base_root=None):
        self.calls = []
        self.roles = {}
        self.closed = False
        self.base_root = Path(base_root) if base_root is not None else None

    def launch(self, role, argv, **kwargs):
        self.calls.append(("launch", role, tuple(kwargs.items())))
        base = None
        if self.base_root is not None:
            base = self.base_root / role
            base.mkdir(parents=True, exist_ok=True)
        record = {"port": 5000 + len(self.roles), "display": f":{200 + len(self.roles)}",
                  "process": FakeProcess(), "desktop": False, "base": base}
        self.roles[role] = record
        return record

    def wait_mcp_ready(self, role, timeout=60.0):
        self.calls.append(("ready", role))
        return True

    def stop_role(self, role, timeout=5.0):
        self.calls.append(("stop", role))

    def start_webdriver(self, binary, timeout=60.0, app_args=None):
        self.calls.append(("webdriver", str(binary), tuple(app_args or ())))
        return object()

    def close(self):
        self.closed = True


INVITATION = "boru://invite?ticket=opaque-secret-value"


def _node_statuses(mapping):
    def reader(port):
        return {"node_id": mapping[port], "active_rooms": []}
    return reader


class LiveFlowTests(unittest.TestCase):
    def setUp(self):
        self.actions = []
        self._tempdir = __import__("tempfile").TemporaryDirectory()
        self.addCleanup(self._tempdir.cleanup)
        self.fake_run = FakeRun(Path(self._tempdir.name))
        self.windows = {}

    def _factory(self, record):
        role = "owner" if record["port"] == 5000 else "recipient"
        accept = (700, 40, 770, 70)
        decline = (790, 40, 868, 70)
        window = FakeWindow(role, self.actions, clipboard=INVITATION,
                            filled={"green": [accept], "red": [decline]},
                            labels={accept: "Accept", decline: "Decline"})
        self.windows[role] = window
        return window

    def _flow(self, **overrides):
        node_ids = {5000: "owner-key-aaaaaaaa", 5001: "recipient-key-bbbbbbbb"}
        rooms = {"before": [], "after": ["room-hex"]}
        calls = {"n": 0}

        def node_reader(port):
            if port == 5000 and calls["n"] > 2:
                return {"node_id": node_ids[port], "active_rooms": rooms["after"]}
            calls["n"] += 1
            return {"node_id": node_ids[port], "active_rooms": rooms["before"]}

        self.mcp_calls = []
        def mcp_result(port, method, params=None, timeout=5.0):
            self.mcp_calls.append((port, method, params))
            if method == "boru_gui_send_friend_request":
                return {"sent": True, "action_id": "test-send-action"}
            if method == "boru_gui_wait_for_state":
                return {"reached": True, "snapshot": {"active_screen": "FriendRequests"}}
            if method == "boru_get_gui_snapshot":
                return {"active_screen": "Chat", "active_room": "ab" * 32}
            return {"accepted": True, "action_id": "test-action"}

        patches = {
            "owner_node_status": node_reader,
            "_mcp_result": mcp_result,
            "accept_room_invitation": mock.Mock(return_value={
                "driver_accept_actions": 1, "room_present_before": False,
                "before_participant_count": 0, "after_participant_count": 1,
                "membership_transition": True, "owner_peer_transition": True,
                "owner_room_read": True}),
            "select_existing_profile": mock.Mock(return_value=1),
            "NativeRun": mock.Mock(return_value=self.fake_run),
        }
        patches.update(overrides)
        return patches

    def test_flow_uses_guarded_friend_route_and_verifies_native_accept(self):
        patches = self._flow()
        with mock.patch.multiple(coordinator, **patches):
            result = coordinator.run_live_flow(
                boru_bin=Path("bin"), desktop_bin=Path("desktop"), timeout=5,
                owner_ui=self._factory)
        self.assertEqual(result["driver_accept_actions"], 1)
        self.assertTrue(result["membership_transition"])
        self.assertTrue(result["owner_friend_request_action_queued"])
        patches["select_existing_profile"].assert_called_once_with(mock.ANY, timeout=5)
        self.assertIn((5000, "boru_gui_send_friend_request",
                       {"peer_id": "recipient-key-bbbbbbbb"}), self.mcp_calls)
        self.assertIn((5000, "boru_gui_open_invite_dialog", None), self.mcp_calls)
        self.assertNotIn(("owner", "type", "recipient-key-bbbbbbbb"), self.actions)
        self.assertFalse([action for action in self.actions if action[1] == "click_right_box"])
        self.assertIn(("recipient", "click_xy", 735, 55), self.actions)
        self.assertIn(("owner", "rail", "Groups"), self.actions)
        self.assertIn(("owner", "dialog_action", "Create Group"), self.actions)
        self.assertIn(("owner", "wait_field", (1, 1, 2, 2), "brt057-membership"),
                      self.actions)
        self.assertIn(("owner", "dialog_action_band", "Send Invite"), self.actions)
        # The recipient Iced host releases the shared profile before WebDriver.
        order = [call[0] for call in self.fake_run.calls]
        self.assertLess(order.index("stop"), order.index("webdriver"))
        webdriver_args = [call[2] for call in self.fake_run.calls if call[0] == "webdriver"][0]
        self.assertEqual(len(webdriver_args), 1)
        invitation_path = Path(webdriver_args[0])
        self.assertTrue(invitation_path.name.endswith(".boru-invite"))
        self.assertEqual(invitation_path.read_text(encoding="utf-8"), "opaque-secret-value")
        self.assertEqual(invitation_path.stat().st_mode & 0o777, 0o600)
        self.assertEqual(invitation_path.parent.stat().st_mode & 0o777, 0o700)
        self.assertNotIn(INVITATION, webdriver_args)

    def test_flow_result_is_redacted(self):
        patches = self._flow()
        with mock.patch.multiple(coordinator, **patches):
            result = coordinator.run_live_flow(boru_bin=Path("bin"), desktop_bin=Path("desktop"),
                                               timeout=5, owner_ui=self._factory)
        published = json.dumps(result)
        for secret in ("opaque-secret-value", "recipient-key-bbbbbbbb", "owner-key-aaaaaaaa"):
            self.assertNotIn(secret, published)
        self.assertTrue(result["owner_friend_request_action_queued"])
        self.assertEqual(set(result) - {
            "owner_friend_request_action_queued",
            "owner_endpoint_verified", "recipient_endpoint_verified", "distinct_endpoints",
            "owner_node_status_read", "owner_room_status_read", "owner_room_fingerprint",
            "recipient_snapshot_read", "driver_accept_actions",
            "recipient_room_present_before", "before_participant_count",
            "after_participant_count", "membership_transition", "owner_room_peer_transition",
        }, set())

    def test_flow_fails_closed_when_identities_collide(self):
        patches = self._flow(owner_node_status=lambda port: {"node_id": "same-key-cccccccc",
                                                            "active_rooms": []})
        with mock.patch.multiple(coordinator, **patches):
            with self.assertRaises(coordinator.LiveFlowError):
                coordinator.run_live_flow(boru_bin=Path("bin"), desktop_bin=Path("desktop"), timeout=5,
                                          owner_ui=self._factory)
        self.assertFalse([call for call in self.fake_run.calls if call[0] == "webdriver"])

    def test_owned_run_is_closed_on_failure(self):
        patches = self._flow()
        patches["_send_owner_friend_request"] = mock.Mock(
            side_effect=coordinator.LiveFlowError("ui failed"))
        with mock.patch.multiple(coordinator, **patches):
            with self.assertRaises(coordinator.LiveFlowError):
                coordinator.run_live_flow(boru_bin=Path("bin"), desktop_bin=Path("desktop"), timeout=5,
                                          owner_ui=self._factory)
        self.assertTrue(self.fake_run.closed)


class AcceptanceObservationTests(unittest.TestCase):
    def test_absent_room_before_click_is_reported_as_absence(self):
        webdriver = object()
        with mock.patch.object(coordinator, "_mcp_endpoint_owned", return_value=True), \
             mock.patch.object(coordinator, "_owner_peer_count", side_effect=[0, 1]), \
             mock.patch.object(coordinator, "read_app_snapshot",
                              side_effect=["before", "after"]), \
             mock.patch.object(coordinator, "participant_count_optional", side_effect=[None, 1]), \
             mock.patch.object(coordinator, "click_accept", return_value=1) as click:
            result = coordinator.accept_room_invitation(
                owner_port=1234, owner_process=FakeProcess(), webdriver=webdriver,
                room_id="room", fingerprint="fp", timeout=1)
        click.assert_called_once_with(webdriver)
        self.assertFalse(result["room_present_before"])
        self.assertEqual(result["before_participant_count"], 0)
        self.assertEqual(result["after_participant_count"], 1)
        self.assertTrue(result["membership_transition"])
        self.assertTrue(result["owner_peer_transition"])

    def test_desktop_identity_must_own_the_invitation(self):
        with mock.patch.object(coordinator, "_mcp_endpoint_owned", return_value=True), \
             mock.patch.object(coordinator, "_owner_peer_count", return_value=0), \
             mock.patch.object(coordinator, "read_app_snapshot",
                               return_value={"snapshot": {"identity": {"id": "other-peer"}}}), \
             mock.patch.object(coordinator, "click_accept") as click:
            with self.assertRaises(coordinator.LiveFlowError):
                coordinator.accept_room_invitation(
                    owner_port=1234, owner_process=FakeProcess(), webdriver=object(),
                    room_id="room", fingerprint="fp", timeout=1,
                    expected_recipient_id="invited-peer")
        click.assert_not_called()

    def test_owner_endpoint_failure_blocks_click(self):
        with mock.patch.object(coordinator, "_mcp_endpoint_owned", return_value=False), \
             mock.patch.object(coordinator, "click_accept") as click:
            with self.assertRaises(coordinator.LiveFlowError):
                coordinator.accept_room_invitation(
                    owner_port=1234, owner_process=FakeProcess(), webdriver=object(),
                    room_id="room", fingerprint="fp", timeout=1)
        click.assert_not_called()

    def test_click_failure_does_not_publish_action_count(self):
        with mock.patch.object(coordinator, "_mcp_endpoint_owned", return_value=True), \
             mock.patch.object(coordinator, "_owner_peer_count", return_value=0), \
             mock.patch.object(coordinator, "read_app_snapshot", return_value="before"), \
             mock.patch.object(coordinator, "participant_count_optional", return_value=None), \
             mock.patch.object(coordinator, "click_accept", side_effect=RuntimeError("click failed")):
            with self.assertRaisesRegex(RuntimeError, "click failed"):
                coordinator.accept_room_invitation(
                    owner_port=1234, owner_process=FakeProcess(), webdriver=object(),
                    room_id="room", fingerprint="fp", timeout=1)


class GroupDialogTests(unittest.TestCase):
    """The create-group dialog must verify its typed value in the field row."""

    def test_active_group_room_reads_the_open_chat_topic_from_the_gui_snapshot(self):
        room_id = "ab" * 32
        with mock.patch.object(coordinator, "_mcp_result",
                               return_value={"active_screen": "Chat", "active_room": room_id}) as call:
            self.assertEqual(coordinator._active_group_room(5000), room_id)
        call.assert_called_once_with(5000, "boru_get_gui_snapshot")

    def test_active_group_room_fails_closed_without_an_open_chat_topic(self):
        for snapshot in (
            {"active_screen": "Groups", "active_room": "ab" * 32},
            {"active_screen": "Chat", "active_room": None},
            {"active_screen": "Chat", "active_room": "not-hex"},
            {"active_screen": "Chat", "active_room": "ab" * 31},
        ):
            with self.subTest(snapshot=snapshot), \
                 mock.patch.object(coordinator, "_mcp_result", return_value=snapshot):
                with self.assertRaises(coordinator.LiveFlowError):
                    coordinator._active_group_room(5000)

    def test_group_name_is_verified_in_the_bounded_field_row(self):
        actions = []
        window = FakeWindow("owner", actions)
        coordinator._create_group(window, "brt057-membership", timeout=1)
        self.assertIn(("owner", "type", "brt057-membership"), actions)
        self.assertIn(("owner", "wait_field", (1, 1, 2, 2), "brt057-membership"), actions)
        # The whole-window token wait cannot resolve small input text; the only
        # token wait is the post-creation system message proving the dialog closed.
        token_waits = [action for action in actions if action[1] == "wait_token"]
        self.assertEqual(token_waits, [("owner", "wait_token", "createdticketcopied")])
        self.assertLess(actions.index(("owner", "type", "brt057-membership")),
                        actions.index(("owner", "wait_field", (1, 1, 2, 2),
                                       "brt057-membership")))
        self.assertLess(actions.index(("owner", "dialog_action", "Create Group")),
                        actions.index(("owner", "wait_token", "createdticketcopied")))

    def test_group_dialog_fails_closed_without_a_verified_field_value(self):
        class Window(FakeWindow):
            def wait_field_value(self, label_box, token, timeout=30.0):
                raise OwnerUiError("field value is absent or not unique")

        actions = []
        window = Window("owner", actions)
        with self.assertRaises(OwnerUiError):
            coordinator._create_group(window, "brt057-membership", timeout=1)
        self.assertFalse([action for action in actions if action[1] == "dialog_action"])


class IncomingRequestTests(unittest.TestCase):
    """The contact prerequisite must click only a verified, unique row control."""

    ACCEPT = (700, 40, 770, 70)
    DECLINE = (790, 40, 868, 70)

    def _window(self, *, filled=None, labels=None):
        default_filled = {"green": [self.ACCEPT], "red": [self.DECLINE]}
        default_labels = {self.ACCEPT: "Accept", self.DECLINE: "Decline"}
        return FakeWindow("recipient", [], filled=filled or default_filled,
                          labels=labels or default_labels)

    def test_accept_clicks_the_verified_green_control(self):
        window = self._window()
        with mock.patch.object(coordinator, "_navigate_owner_to_friends") as navigate:
            coordinator._accept_friend_request(12345, window, timeout=2)
        navigate.assert_called_once_with(12345, window, 2)
        self.assertIn(("recipient", "click_xy", 735, 55), window.actions)
        # The row is re-read after the click: the control must be gone.
        self.assertEqual([action for action in window.actions if action[1] == "filled"][-1],
                         ("recipient", "filled", "green"))

    def test_accept_refuses_a_row_whose_labels_do_not_match(self):
        labels = {self.ACCEPT: "Decline", self.DECLINE: "Accept"}
        with mock.patch.object(coordinator, "_navigate_owner_to_friends"):
            with self.assertRaises(coordinator.LiveFlowError):
                coordinator._accept_friend_request(12345, self._window(labels=labels), timeout=0.3)

    def test_accept_refuses_an_ambiguous_row(self):
        filled = {"green": [self.ACCEPT, (500, 40, 570, 70)], "red": [self.DECLINE]}
        with mock.patch.object(coordinator, "_navigate_owner_to_friends"):
            with self.assertRaises(coordinator.LiveFlowError):
                coordinator._accept_friend_request(12345, self._window(filled=filled), timeout=0.3)

    def test_accept_fails_closed_when_the_row_never_renders(self):
        window = self._window(filled={"green": [], "red": []})
        with mock.patch.object(coordinator, "_navigate_owner_to_friends"):
            with self.assertRaises(coordinator.LiveFlowError):
                coordinator._accept_friend_request(12345, window, timeout=0.3)
        self.assertFalse([action for action in window.actions if action[1] == "click_xy"])

    def test_accept_retries_until_the_row_appears(self):
        attempts = []

        class Window(FakeWindow):
            def filled_rectangles(self, *, offset=(0, 0), size=None, kind="green", **kwargs):
                if kind == "green":
                    attempts.append(kind)
                    if len(attempts) < 3:
                        return []
                return super().filled_rectangles(offset=offset, size=size, kind=kind, **kwargs)

        window = Window("recipient", [], filled={"green": [self.ACCEPT], "red": [self.DECLINE]},
                        labels={self.ACCEPT: "Accept", self.DECLINE: "Decline"})
        with mock.patch.object(coordinator, "_navigate_owner_to_friends"):
            coordinator._accept_friend_request(12345, window, timeout=5)
        self.assertEqual(len(attempts), 4)  # three lookups plus the post-click re-read
        self.assertIn(("recipient", "click_xy", 735, 55), window.actions)

    def test_owner_friends_navigation_waits_for_friends_screen_state(self):
        window = mock.Mock()
        with mock.patch.object(coordinator, "_mcp_result", side_effect=[
                {"accepted": True, "action_id": "private-action-id"},
                {"reached": True, "snapshot": {"active_screen": "FriendRequests"}},
        ]) as call:
            coordinator._navigate_owner_to_friends(12345, window, 4)
        self.assertEqual(call.call_args_list, [
            mock.call(12345, "boru_gui_navigate", {"destination": "friends"}),
            mock.call(
                12345,
                "boru_gui_wait_for_state",
                {"condition": {"type": "screen_is", "expected": "FriendRequests"},
                 "timeout_ms": 4000},
                timeout=6.0,
            ),
        ])
        window.wait_for.assert_not_called()

    def test_owner_friends_navigation_fails_closed_when_screen_state_is_not_reached(self):
        window = mock.Mock()
        with mock.patch.object(coordinator, "_mcp_result", side_effect=[
                {"accepted": True, "action_id": "private-action-id"},
                {"reached": False, "timed_out": True},
        ]):
            with self.assertRaisesRegex(coordinator.LiveFlowError,
                                        "bounded UI state did not appear"):
                coordinator._navigate_owner_to_friends(12345, window, 4)
        window.wait_for.assert_not_called()

    def test_owner_friends_navigation_fails_closed_when_action_rejected(self):
        window = mock.Mock()
        with mock.patch.object(coordinator, "_mcp_result", return_value={"accepted": False}):
            with self.assertRaises(coordinator.LiveFlowError):
                coordinator._navigate_owner_to_friends(12345, window, 4)
        window.wait_for.assert_not_called()

    def test_friend_token_reads_the_rendered_label_from_the_pane(self):
        class Window:
            def wait_for_token(self, token, timeout=30.0):
                raise OwnerUiError("absent")

            def words(self, **kwargs):
                return [{"text": "Manage", "box": (1, 1, 2, 2)},
                        {"text": "697fd7379d", "box": (10, 90, 90, 104)}]

        token = coordinator._friend_token(Window(), "brtrecipient", "recipient-key-bbbbbbbb", 2)
        self.assertEqual(token, "697fd7379d")

    def test_friend_token_prefers_a_rendered_display_name(self):
        class Window:
            def wait_for_token(self, token, timeout=30.0):
                return (1, 1)

            def words(self, **kwargs):
                raise AssertionError("pane read must not happen when the name renders")

        token = coordinator._friend_token(Window(), "brtrecipient", "recipient-key-bbbbbbbb", 2)
        self.assertEqual(token, "brtrecipient")

    def test_friend_token_fails_closed_when_no_label_is_rendered(self):
        class Window:
            def wait_for_token(self, token, timeout=30.0):
                raise OwnerUiError("absent")

            def words(self, **kwargs):
                return [{"text": "Manage", "box": (1, 1, 2, 2)}]

            def find_keyed_label(self, expected, **kwargs):
                raise OwnerUiError("keyed label is absent or not unique")

        with self.assertRaises(coordinator.LiveFlowError):
            coordinator._friend_token(Window(), "brtrecipient", "recipient-key-bbbbbbbb", 0.2)

    def test_friend_token_anchors_a_misread_short_key_to_the_recipient_key(self):
        class Window:
            def wait_for_token(self, token, timeout=30.0):
                raise OwnerUiError("absent")

            def words(self, **kwargs):
                return [{"text": "af65354afl", "box": (10, 40, 90, 54)}]

            def find_keyed_label(self, expected, **kwargs):
                assert expected == "af65354af1", expected
                return (10, 40, 90, 54)

        token = coordinator._friend_token(
            Window(), "brtrecipient", "af65354af1" + "0" * 54, 2)
        self.assertEqual(token, "af65354af1")

    def test_invite_member_locates_a_short_key_label_in_the_dialog(self):
        actions = []
        window = FakeWindow("owner", actions, clipboard=INVITATION)
        peer_key = "af65354af1" + "0" * 49 + "9f3a7"
        with mock.patch.object(coordinator, "_mcp_result",
                               return_value={"accepted": True, "action_id": "test-action"}) as call:
            uri = coordinator._invite_member(5000, window, "af65354af1", peer_key, timeout=1)
        self.assertEqual(uri, INVITATION)
        call.assert_called_once_with(5000, "boru_gui_open_invite_dialog")
        # The picker row renders the peer's 5-hex suffix, not the sidebar label.
        self.assertIn(("owner", "keyed_label", "9f3a7", (0, 2),
                       (1280, 898)), actions)
        self.assertIn(("owner", "toggle", (1, 1, 2, 2), 1280), actions)
        self.assertIn(("owner", "dialog_action_band", "Send Invite"), actions)
        self.assertFalse([action for action in actions if action[1] == "find_box"
                          and action[2] == "af65354af1"])
        # The invite dialog opens through the guarded action, never a guessed click.
        self.assertFalse([action for action in actions if action[1] == "click"
                          and action[2] == "Invite Member"])

    def test_invite_member_prefers_a_rendered_display_name_in_the_dialog(self):
        actions = []
        window = FakeWindow("owner", actions, clipboard=INVITATION)
        peer_key = "af65354af1" + "0" * 49 + "9f3a7"
        with mock.patch.object(coordinator, "_mcp_result",
                               return_value={"accepted": True, "action_id": "test-action"}):
            uri = coordinator._invite_member(5000, window, "brtrecipient", peer_key, timeout=1)
        self.assertEqual(uri, INVITATION)
        self.assertIn(("owner", "find_box_region", "brtrecipient", (0, 2), (1280, 898)),
                      actions)
        self.assertFalse([action for action in actions if action[1] == "keyed_label"])

    def test_invite_member_fails_closed_when_no_label_candidate_matches(self):
        class Window(FakeWindow):
            def find_keyed_label(self, expected, *, offset=(0, 0), size=None):
                self.actions.append((self.role, "keyed_label", expected))
                raise OwnerUiError("keyed label is absent or not unique")

        actions = []
        window = Window("owner", actions, clipboard=INVITATION)
        peer_key = "af65354af1" + "0" * 49 + "9f3a7"
        with mock.patch.object(coordinator, "_mcp_result",
                               return_value={"accepted": True, "action_id": "test-action"}):
            with self.assertRaises(OwnerUiError):
                coordinator._invite_member(5000, window, "af65354af1", peer_key, timeout=1)
        self.assertFalse([action for action in actions if action[1] == "toggle"])
        self.assertFalse([action for action in actions if action[1] == "dialog_action"])

    def test_invite_member_fails_closed_when_the_dialog_action_is_rejected(self):
        actions = []
        window = FakeWindow("owner", actions, clipboard=INVITATION)
        peer_key = "af65354af1" + "0" * 49 + "9f3a7"
        with mock.patch.object(coordinator, "_mcp_result", return_value={"accepted": False}):
            with self.assertRaises(coordinator.LiveFlowError):
                coordinator._invite_member(5000, window, "af65354af1", peer_key, timeout=1)
        self.assertFalse([action for action in actions if action[1] == "wait"])


class ColdStartInvitationFileTests(unittest.TestCase):
    def test_decodes_the_official_percent_encoded_ticket_payload(self):
        payload = "boru-managed2:ab:cd ef/+~"
        encoded = "".join(
            char if char.isalnum() or char in "-_.~" else f"%{byte:02X}"
            for char in payload for byte in char.encode("utf-8")
        )
        self.assertEqual(
            coordinator._decode_invitation_payload(f"{coordinator.INVITATION_PREFIX}{encoded}"),
            payload,
        )

    def test_rejects_non_strict_or_foreign_invitation_uris(self):
        for bad in ("boru://invite?ticket=", "boru://invite?ticket=a+b",
                    "boru://invite?ticket=a%2", "boru://invite?ticket=a%zz",
                    "boru://invite?ticket=a%FF", "boru-invite:boru-managed2:a",
                    "boru://invite?ticket=a&extra=1", "boru://invite?ticket=a#frag"):
            with self.subTest(bad=bad):
                with self.assertRaises(coordinator.LiveFlowError):
                    coordinator._decode_invitation_payload(bad)

    def test_stages_a_unique_private_file_under_the_recipient_root(self):
        with __import__("tempfile").TemporaryDirectory() as temp:
            base = Path(temp) / "recipient"
            base.mkdir()
            first = coordinator._stage_cold_start_invitation({"base": base}, INVITATION)
            second = coordinator._stage_cold_start_invitation({"base": base}, INVITATION)
            self.assertNotEqual(first, second)
            for path in (first, second):
                self.assertTrue(path.is_relative_to(base))
                self.assertEqual(path.name.endswith(".boru-invite"), True)
                self.assertEqual(path.read_text(encoding="utf-8"), "opaque-secret-value")
                self.assertEqual(path.stat().st_mode & 0o777, 0o600)
                self.assertEqual(path.parent.stat().st_mode & 0o777, 0o700)

    def test_requires_the_recipient_profile_root(self):
        with self.assertRaises(coordinator.LiveFlowError):
            coordinator._stage_cold_start_invitation({}, INVITATION)


class MainRedactionTests(unittest.TestCase):
    def test_safe_ui_diagnostic_is_allowlisted(self):
        self.assertEqual(
            coordinator._safe_error_detail(OwnerUiError("label is absent or not unique in the owned window")),
            "label is absent or not unique in the owned window",
        )
        self.assertEqual(
            coordinator._safe_error_detail(OwnerUiError("field value is absent or not unique")),
            "field value is absent or not unique",
        )
        self.assertIsNone(coordinator._safe_error_detail(OwnerUiError(INVITATION)))

    def test_failure_output_names_only_the_exception_class(self):
        error = coordinator.LiveFlowError(INVITATION + " type_text peer-key")
        with mock.patch.object(coordinator, "run_live_flow", side_effect=error), \
             mock.patch("sys.argv", ["coordinator", "--boru-bin", __file__,
                                     "--desktop-bin", __file__]):
            stderr = io.StringIO()
            with redirect_stderr(stderr), redirect_stdout(io.StringIO()):
                code = coordinator.main()
        self.assertEqual(code, 1)
        self.assertNotIn("opaque-secret-value", stderr.getvalue())
        self.assertEqual(json.loads(stderr.getvalue())["error"], "LiveFlowError")

    def test_main_closes_owned_run_after_runtime_failure(self):
        temp_manager = mock.MagicMock()
        temp_manager.__enter__.return_value = "/mnt/500/brt057-test-root"
        run = mock.MagicMock()
        run.__enter__.return_value = run
        run.__exit__.return_value = False
        with mock.patch.object(coordinator.tempfile, "TemporaryDirectory", return_value=temp_manager), \
             mock.patch.object(coordinator, "NativeRun", return_value=run) as native_run, \
             mock.patch.object(coordinator, "run_live_flow",
                               side_effect=coordinator.LiveFlowError("safe failure")), \
             mock.patch("sys.argv", ["coordinator", "--boru-bin", __file__,
                                     "--desktop-bin", __file__]), \
             redirect_stderr(io.StringIO()), redirect_stdout(io.StringIO()):
            code = coordinator.main()
        self.assertEqual(code, 1)
        native_run.assert_called_once_with(root=Path("/mnt/500/brt057-test-root"))
        run.__exit__.assert_called_once()


if __name__ == "__main__":
    unittest.main()
