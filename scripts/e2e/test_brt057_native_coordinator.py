import io
import json
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

from scripts.e2e import brt057_native_coordinator as coordinator


class FakeProcess:
    pid = 4242

    def poll(self):
        return None


class FakeWindow:
    """Records owner-UI actions; serves one prepared clipboard value."""

    def __init__(self, role, actions, clipboard=""):
        self.role = role
        self.actions = actions
        self.clipboard_value = clipboard

    def wait_for(self, label, timeout=30.0):
        self.actions.append((self.role, "wait", label))
        return (1, 1)

    def wait_for_token(self, token, timeout=30.0):
        self.actions.append((self.role, "wait_token", token))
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

    def find_box(self, label):
        self.actions.append((self.role, "find_box", label))
        return (1, 1, 2, 2)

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

    def click_right_of(self, anchor, label):
        self.actions.append((self.role, "click_right", anchor, label))
        return (1, 1)

    def click_below_box(self, box, token):
        self.actions.append((self.role, "click_below_box", tuple(box), token))
        return (1, 1)

    def click_dialog_action(self, label, threshold=None):
        self.actions.append((self.role, "dialog_action", label))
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


class FakeRun:
    def __init__(self):
        self.calls = []
        self.roles = {}
        self.closed = False

    def launch(self, role, argv, **kwargs):
        self.calls.append(("launch", role, tuple(kwargs.items())))
        record = {"port": 5000 + len(self.roles), "display": f":{200 + len(self.roles)}",
                  "process": FakeProcess(), "desktop": False}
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
        self.fake_run = FakeRun()
        self.windows = {}

    def _factory(self, record):
        role = "owner" if record["port"] == 5000 else "recipient"
        window = FakeWindow(role, self.actions, clipboard=INVITATION)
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

        patches = {
            "owner_node_status": node_reader,
            "accept_room_invitation": mock.Mock(return_value={
                "driver_accept_actions": 1, "room_present_before": False,
                "before_participant_count": 0, "after_participant_count": 1,
                "membership_transition": True, "owner_peer_transition": True,
                "owner_room_read": True}),
            "NativeRun": mock.Mock(return_value=self.fake_run),
        }
        patches.update(overrides)
        return patches

    def test_flow_drives_real_ui_prerequisite_and_one_native_accept(self):
        patches = self._flow()
        with mock.patch.multiple(coordinator, **patches):
            result = coordinator.run_live_flow(
                boru_bin=Path("bin"), desktop_bin=Path("desktop"), timeout=5,
                owner_ui=self._factory)
        self.assertEqual(result["driver_accept_actions"], 1)
        self.assertTrue(result["membership_transition"])
        kinds = [action[1] for action in self.actions if action[0] == "owner"]
        self.assertEqual(kinds[:6], ["wait", "click", "wait", "wait", "find_box", "click_box"])
        typed = [action[2] for action in self.actions if action[1] == "type"][0]
        self.assertEqual(typed, "recipient-key-bbbbbbbb")
        self.assertIn(("owner", "click_right_box", (1, 1, 2, 2), "Send"), self.actions)
        self.assertIn(("recipient", "click_left", "Decline", "Accept"), self.actions)
        self.assertIn(("owner", "rail", "Groups"), self.actions)
        self.assertIn(("owner", "dialog_action", "Create Group"), self.actions)
        self.assertIn(("owner", "dialog_action", "Send Invite"), self.actions)
        # The recipient Iced host releases the shared profile before WebDriver.
        order = [call[0] for call in self.fake_run.calls]
        self.assertLess(order.index("stop"), order.index("webdriver"))
        webdriver_args = [call[2] for call in self.fake_run.calls if call[0] == "webdriver"][0]
        self.assertEqual(webdriver_args, (INVITATION,))

    def test_flow_result_is_redacted(self):
        patches = self._flow()
        with mock.patch.multiple(coordinator, **patches):
            result = coordinator.run_live_flow(boru_bin=Path("bin"), desktop_bin=Path("desktop"),
                                               timeout=5, owner_ui=self._factory)
        published = json.dumps(result)
        for secret in ("opaque-secret-value", "recipient-key-bbbbbbbb", "owner-key-aaaaaaaa"):
            self.assertNotIn(secret, published)
        self.assertEqual(set(result) - {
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


class MainRedactionTests(unittest.TestCase):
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


if __name__ == "__main__":
    unittest.main()
