"""Unit contracts for the real two-peer driver; no apps or peers are started."""
from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import unittest

MODULE = Path(__file__).with_name("friend_lifecycle_driver.py")
spec = importlib.util.spec_from_file_location("friend_lifecycle_driver", MODULE)
if spec is None or spec.loader is None:
    raise RuntimeError("could not load friend lifecycle driver")
runner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)


class FriendLifecycleDriverTests(unittest.TestCase):
    def test_action_state_reads_real_lifecycle_status_shape(self):
        self.assertEqual(
            runner.action_state({"found": True, "status": {"state": "app_message_handled"}}),
            "app_message_handled",
        )
        self.assertEqual(
            runner.action_state({"found": True, "status": {"state": "Completed"}}),
            "completed",
        )
        self.assertIsNone(runner.action_state({"found": False}))
        self.assertIsNone(runner.action_state({"found": True, "status": {"status": "processed"}}))

    def test_request_lookup_requires_peer_direction_and_terminal_status(self):
        peer_a = "a" * 64
        peer_b = "b" * 64
        request_id = "aaaaaaaa:bbbbbbbb:1234"
        snapshot = {
            "incoming_friend_requests": [
                {"request_id": request_id, "peer_id": peer_b, "status": "Pending"},
                {"request_id": "cccccccc:dddddddd:5678", "peer_id": peer_a, "status": "Declined"},
            ],
            "outgoing_friend_requests": [
                {"request_id": "eeeeeeee:ffffffff:abcd", "peer_id": peer_b, "status": "Accepted"},
            ],
        }
        self.assertEqual(
            runner.find_request(snapshot, "incoming", peer_b, "pending")["request_id"],
            request_id,
        )
        self.assertIsNone(runner.find_request(snapshot, "incoming", peer_b, "accepted"))
        self.assertIsNone(runner.find_request(snapshot, "outgoing", peer_a, "accepted"))
        with self.assertRaises(ValueError):
            runner.find_request(snapshot, "unknown", peer_a, "pending")

    def test_evidence_summary_contains_state_but_no_peer_or_request_ids(self):
        peer_id = "a" * 64
        request_id = "aaaaaaaa:bbbbbbbb:1234"
        snapshot = {
            "active_screen": "FriendRequests",
            "neighbor_count": 1,
            "friend_count": 1,
            "incoming_friend_requests": [
                {"request_id": request_id, "peer_id": peer_id, "status": "Accepted"}
            ],
            "outgoing_friend_requests": [
                {"request_id": request_id, "peer_id": peer_id, "status": "Declined"}
            ],
        }
        summary = runner.summarize_snapshot(snapshot)
        encoded = json.dumps(summary)
        self.assertEqual(summary["incoming_statuses"], ["Accepted"])
        self.assertEqual(summary["outgoing_statuses"], ["Declined"])
        self.assertNotIn(peer_id, encoded)
        self.assertNotIn(request_id, encoded)

    def test_redactor_masks_full_keys_short_ids_and_request_ids(self):
        text = "node=0x" + "a" * 64 + " short=deadbeef request=aaaaaaaa:bbbbbbbb:1234"
        redacted = runner.redact_text(text)
        self.assertNotIn("a" * 64, redacted)
        self.assertNotIn("deadbeef", redacted)
        self.assertNotIn("aaaaaaaa:bbbbbbbb:1234", redacted)
        self.assertIn("[REDACTED_REQUEST]", redacted)

    def test_runtime_timeout_is_bounded(self):
        self.assertEqual(runner.bounded_timeout(300), 300)
        for value in (0, 59, 901):
            with self.subTest(value=value), self.assertRaises(ValueError):
                runner.bounded_timeout(value)

    def test_obsolete_mock_and_browser_paths_are_absent(self):
        source = MODULE.read_text(encoding="utf-8").lower()
        for obsolete in (
            "selenium",
            "webdriver",
            "boru_gui_friend_request_state",
            "boru_gui_friend_request_action",
            "boru_gui_create_test_identity",
            "get_app_snapshot",
        ):
            with self.subTest(obsolete=obsolete):
                self.assertNotIn(obsolete, source)


if __name__ == "__main__":
    unittest.main()
