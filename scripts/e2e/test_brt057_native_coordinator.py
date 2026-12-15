import io
import json
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

from scripts.e2e import brt057_native_coordinator as coordinator
from scripts.e2e.brt057_owner_ui import OwnerUiError


class FakeProcess:
    pid = 4242

    def poll(self):
        return None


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
        self.actions.append((self.role, "toggle", tuple(label_box)))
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

        patches = {
            "owner_node_status": node_reader,
            "_mcp_result": lambda port, method, params=None, timeout=5.0: {
                "accepted": True, "action_id": "test-action"},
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
        self.assertIn(("recipient", "click_xy", 735, 55), self.actions)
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
        coordinator._accept_friend_request(window, timeout=2)
        self.assertIn(("recipient", "click_xy", 735, 55), window.actions)
        # The row is re-read after the click: the control must be gone.
        self.assertEqual([action for action in window.actions if action[1] == "filled"][-1],
                         ("recipient", "filled", "green"))

    def test_accept_refuses_a_row_whose_labels_do_not_match(self):
        labels = {self.ACCEPT: "Decline", self.DECLINE: "Accept"}
        with self.assertRaises(coordinator.LiveFlowError):
            coordinator._accept_friend_request(self._window(labels=labels), timeout=0.3)

    def test_accept_refuses_an_ambiguous_row(self):
        filled = {"green": [self.ACCEPT, (500, 40, 570, 70)], "red": [self.DECLINE]}
        with self.assertRaises(coordinator.LiveFlowError):
            coordinator._accept_friend_request(self._window(filled=filled), timeout=0.3)

    def test_accept_fails_closed_when_the_row_never_renders(self):
        window = self._window(filled={"green": [], "red": []})
        with self.assertRaises(coordinator.LiveFlowError):
            coordinator._accept_friend_request(window, timeout=0.3)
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
        coordinator._accept_friend_request(window, timeout=5)
        self.assertEqual(len(attempts), 4)  # three lookups plus the post-click re-read
        self.assertIn(("recipient", "click_xy", 735, 55), window.actions)

    def test_owner_friends_navigation_requires_accepted_action_and_rendered_pane(self):
        window = mock.Mock()
        with mock.patch.object(coordinator, "_mcp_result", return_value={
                "accepted": True, "action_id": "private-action-id"}) as call:
            coordinator._navigate_owner_to_friends(12345, window, 4)
        call.assert_called_once_with(12345, "boru_gui_navigate", {"destination": "friends"})
        window.wait_for.assert_called_once_with("Friends", 4)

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

        with self.assertRaises(coordinator.LiveFlowError):
            coordinator._friend_token(Window(), "brtrecipient", "recipient-key-bbbbbbbb", 0.2)


class MainRedactionTests(unittest.TestCase):
    def test_safe_ui_diagnostic_is_allowlisted(self):
        self.assertEqual(
            coordinator._safe_error_detail(OwnerUiError("label is absent or not unique in the owned window")),
            "label is absent or not unique in the owned window",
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


if __name__ == "__main__":
    unittest.main()
