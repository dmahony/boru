"""Secret-safety tests for the BRT-057 disposable supervisor."""
import importlib.util
from pathlib import Path
import unittest

SCRIPT = Path(__file__).with_name("brt057_peer_driver.py")
spec = importlib.util.spec_from_file_location("brt057_peer_driver", SCRIPT)
driver = importlib.util.module_from_spec(spec)
spec.loader.exec_module(driver)


class SafeStateTests(unittest.TestCase):
    def test_join_ticket_is_sent_only_on_stdin(self):
        from unittest.mock import patch
        secret_ticket = "ticket-material-never-in-argv"
        command = ["/path/to/boru", "join", "--ticket-stdin"]
        with patch.object(driver.subprocess, "run") as run:
            run.return_value.returncode = 0
            self.assertEqual(driver._join_with_ticket_stdin(
                command, secret_ticket, cwd=Path("."), env={"SAFE": "1"}), 0)
        kwargs = run.call_args.kwargs
        self.assertEqual(run.call_args.args[0], command)
        self.assertEqual(kwargs["input"], (secret_ticket + "\n").encode())
        self.assertNotIn(secret_ticket, repr(run.call_args.args[0]))
        self.assertNotIn(secret_ticket, repr(kwargs["env"]))
        self.assertIs(kwargs["stdout"], driver.subprocess.DEVNULL)
        self.assertIs(kwargs["stderr"], driver.subprocess.DEVNULL)

    def test_join_ticket_helper_rejects_unsafe_invocations(self):
        with self.assertRaisesRegex(ValueError, "one nonempty line"):
            driver._join_with_ticket_stdin(["boru", "join", "--ticket-stdin"],
                                           "first\nsecond", cwd=Path("."), env={})
        with self.assertRaisesRegex(ValueError, "select --ticket-stdin"):
            driver._join_with_ticket_stdin(["boru", "join"], "ticket", cwd=Path("."), env={})

    def test_accepts_counts_and_booleans(self):
        state = {"members": 1, "accepted": True, "actions": {"join": 1}}
        self.assertEqual(driver._safe_state(state), state)

    def test_rejects_nested_ticket_without_echoing_value(self):
        with self.assertRaisesRegex(ValueError, "prohibited field") as caught:
            driver._safe_state({"observer": [{"ticket": "never-print-this"}]})
        self.assertNotIn("never-print-this", str(caught.exception))

    def test_rejects_invitation_and_key_fields(self):
        for key in ("invitation_uri", "private-key", "access_token"):
            with self.subTest(key=key), self.assertRaises(ValueError):
                driver._safe_state({key: "redacted"})

    def test_read_state_requires_live_readiness_and_redacted_counts(self):
        import json
        import tempfile
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "state.json"
            path.write_text(json.dumps({"endpoint_owned": True, "app_api_ready": True,
                                        "participant_count": 2, "action_count": 1,
                                        "peer_fingerprint": "ignored"}))
            observed = driver._read_state(path)
            self.assertEqual(observed, {"endpoint_owned": True, "app_api_ready": True,
                                         "participant_count": 2, "action_count": 1})
            path.write_text(json.dumps({"endpoint_owned": False, "app_api_ready": True,
                                        "participant_count": 0, "action_count": 0}))
            with self.assertRaisesRegex(ValueError, "not ready"):
                driver._read_state(path)

    def test_read_state_rejects_secret_fields_and_boolean_counts(self):
        import json
        import tempfile
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "state.json"
            path.write_text(json.dumps({"ticket": "dont-echo", "endpoint_owned": True,
                                        "app_api_ready": True, "participant_count": 0,
                                        "action_count": 0}))
            with self.assertRaisesRegex(ValueError, "prohibited field") as caught:
                driver._read_state(path)
            self.assertNotIn("dont-echo", str(caught.exception))
            path.write_text(json.dumps({"endpoint_owned": True, "app_api_ready": True,
                                        "participant_count": True, "action_count": 0}))
            with self.assertRaisesRegex(ValueError, "nonnegative integers"):
                driver._read_state(path)

    def test_snapshot_reads_live_participants_from_tauri_response_shape(self):
        response = {"snapshot": {"rooms": [
            {"id": "target-room-private-id", "participant_count": 2},
            {"id": "another-room", "participant_count": 7},
        ]}, "cursor": {"revision": 9}}
        target = driver._room_fingerprint("target-room-private-id")
        self.assertEqual(driver._participant_count(response, target), 2)
        self.assertNotEqual(target, "target-room-private-id")
        self.assertEqual(driver._participant_count(response), 9)
        with self.assertRaisesRegex(ValueError, "missing or ambiguous"):
            driver._participant_count(response, "not-a-room")

    def test_snapshot_revision_is_native_cursor_only(self):
        self.assertEqual(driver._snapshot_revision({"cursor": {"revision": 4}}), 4)
        with self.assertRaisesRegex(ValueError, "event revision"):
            driver._snapshot_revision({"cursor": {"revision": True}})

    def test_tauri_observer_keeps_only_aggregate_state(self):
        class WebDriver:
            def execute_async_script(self, script):
                self.assert_snapshot_call = "get_app_snapshot" in script
                return {"snapshot": {"rooms": [
                    {"id": "private-room-id", "participant_count": 3},
                ]}, "cursor": {"revision": 8}, "identity": {"id": "private-peer-id"}}
        web = WebDriver()
        target = driver._room_fingerprint("private-room-id")
        self.assertEqual(driver._read_tauri_snapshot(web, target),
                         {"participant_count": 3, "event_revision": 8,
                          "room_fingerprint": target})
        self.assertTrue(web.assert_snapshot_call)

    def test_accept_action_count_requires_successful_native_click(self):
        import sys
        import types
        from unittest.mock import patch
        by = types.ModuleType("selenium.webdriver.common.by")
        by.By = types.SimpleNamespace(XPATH="xpath")
        modules = {
            "selenium": types.ModuleType("selenium"),
            "selenium.webdriver": types.ModuleType("selenium.webdriver"),
            "selenium.webdriver.common": types.ModuleType("selenium.webdriver.common"),
            "selenium.webdriver.common.by": by,
        }
        class Button:
            def click(self):
                self.clicked = True
        class WebDriver:
            def find_element(self, strategy, selector):
                self.selector = selector
                return Button()
        web = WebDriver()
        with patch.dict(sys.modules, modules):
            self.assertEqual(driver._click_accept(web), 1)
        self.assertIn("Accept invitation", web.selector)

    def test_failed_accept_click_is_not_counted(self):
        import sys
        import types
        from unittest.mock import patch
        by = types.ModuleType("selenium.webdriver.common.by")
        by.By = types.SimpleNamespace(XPATH="xpath")
        modules = {name: types.ModuleType(name) for name in (
            "selenium", "selenium.webdriver", "selenium.webdriver.common")}
        modules["selenium.webdriver.common.by"] = by
        class Button:
            def click(self):
                raise RuntimeError("webdriver click failed")
        class WebDriver:
            def find_element(self, *_):
                return Button()
        with patch.dict(sys.modules, modules), self.assertRaisesRegex(RuntimeError, "click failed"):
            driver._click_accept(WebDriver())

    def test_snapshot_rejects_invalid_live_count(self):
        with self.assertRaisesRegex(ValueError, "invalid participant count"):
            driver._participant_count({"snapshot": {"rooms": [
                {"participant_count": True},
            ]}})

    def test_loopback_mcp_read_returns_result_and_hides_errors(self):
        import threading
        with __import__("socket").socket() as server:
            server.bind(("127.0.0.1", 0))
            server.listen(1)
            port = server.getsockname()[1]
            def respond():
                conn, _ = server.accept()
                with conn:
                    request = b""
                    while not request.endswith(bytes([10])):
                        request += conn.recv(4096)
                    conn.sendall(b'{"jsonrpc":"2.0","id":1,"result":{"ready":true}}' + bytes([10]))
            thread = threading.Thread(target=respond)
            thread.start()
            self.assertEqual(driver._json_line_call(port, "boru_get_node_status"), {"ready": True})
            thread.join(timeout=2)
            self.assertFalse(thread.is_alive())

    def test_mcp_errors_are_sanitized(self):
        import threading
        with __import__("socket").socket() as server:
            server.bind(("127.0.0.1", 0))
            server.listen(1)
            port = server.getsockname()[1]
            def respond():
                conn, _ = server.accept()
                with conn:
                    while not conn.recv(4096).endswith(bytes([10])):
                        pass
                    conn.sendall(b'{"error":{"message":"secret-value"}}' + bytes([10]))
            thread = threading.Thread(target=respond)
            thread.start()
            with self.assertRaisesRegex(RuntimeError, "application MCP read failed") as caught:
                driver._json_line_call(port, "boru_get_node_status")
            self.assertNotIn("secret-value", str(caught.exception))
            thread.join(timeout=2)

    def test_rejects_non_json_objects(self):
        with self.assertRaises(ValueError):
            driver._safe_state({"state": object()})


if __name__ == "__main__":
    unittest.main()
