"""Source contracts for the React/Tauri driver; no apps or profiles are started."""
from __future__ import annotations

import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock

MODULE = Path(__file__).with_name("friend_lifecycle_driver.py")
spec = importlib.util.spec_from_file_location("friend_lifecycle_driver", MODULE)
if spec is None or spec.loader is None:
    raise RuntimeError("could not load friend lifecycle driver")
runner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)


class FriendLifecycleDriverTests(unittest.TestCase):
    def test_webdriver_session_uses_startup_timeout_then_restores_command_timeout(self):
        remote_connection = Mock()
        web = object()
        webdriver = Mock()
        webdriver.Remote.return_value = web

        result = runner.create_webdriver_session(webdriver, remote_connection, "http://127.0.0.1:1234", object())

        self.assertIs(result, web)
        self.assertEqual(
            remote_connection.set_timeout.call_args_list,
            [unittest.mock.call(60), unittest.mock.call(10)],
        )

    def test_webdriver_session_restores_timeout_when_startup_fails(self):
        remote_connection = Mock()
        webdriver = Mock()
        webdriver.Remote.side_effect = TimeoutError("NEW_SESSION timed out")

        with self.assertRaisesRegex(TimeoutError, "NEW_SESSION timed out"):
            runner.create_webdriver_session(webdriver, remote_connection, "http://127.0.0.1:1234", object())

        self.assertEqual(
            remote_connection.set_timeout.call_args_list,
            [unittest.mock.call(60), unittest.mock.call(10)],
        )

    def test_failure_details_preserve_type_message_and_traceback(self):
        try:
            raise runner.DriverError("WebDriver handshake timed out")
        except runner.DriverError as exc:
            details = runner.failure_details(exc)
        self.assertEqual(details["type"], "DriverError")
        self.assertEqual(details["message"], "WebDriver handshake timed out")
        self.assertIn("DriverError: WebDriver handshake timed out", details["traceback"])
        self.assertIn("test_failure_details_preserve_type_message_and_traceback", details["traceback"])

    def test_tauri_driver_log_is_retained_with_private_permissions(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            runtime = root / "runtime"
            evidence = root / "evidence"
            source = runtime / "a" / "logs" / "tauri-driver.log"
            source.parent.mkdir(parents=True)
            evidence.mkdir()
            source.write_text("driver startup diagnostic\n", encoding="utf-8")

            retained = runner.retain_driver_logs(runtime, evidence)

            self.assertEqual(len(retained), 1)
            target = Path(retained[0])
            self.assertEqual(target.read_text(encoding="utf-8"), "driver startup diagnostic\n")
            self.assertEqual(target.parent.name, "driver-logs")
            self.assertEqual(target.stat().st_mode & 0o777, 0o600)
            self.assertEqual(target.parent.stat().st_mode & 0o777, 0o700)

    def test_button_prefix_matches_icon_decorated_navigation_label(self):
        class Button:
            text = "♙ People"

            @staticmethod
            def is_enabled():
                return True

        class Web:
            @staticmethod
            def find_elements(by, selector):
                self.assertEqual((by, selector), ("tag name", "button"))
                return [Button()]

        lifecycle = runner.ReactLifecycleRun.__new__(runner.ReactLifecycleRun)
        lifecycle.By = type("By", (), {"TAG_NAME": "tag name"})
        self.assertEqual(lifecycle._button(Web(), "People", prefix=True).text, "♙ People")
        self.assertFalse(lifecycle._button(Web(), "People"))
    def test_driver_logs_and_onboarding_screenshot_are_retained(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            runtime = root / "runtime"
            evidence = root / "evidence"
            runtime.mkdir()
            evidence.mkdir()
            screenshot = runtime / "onboarding-timeout.png"
            screenshot.write_bytes(b"png fixture")

            retained = runner.retain_onboarding_screenshot(runtime, evidence)

            self.assertEqual(Path(retained).read_bytes(), b"png fixture")
            self.assertEqual(Path(retained).stat().st_mode & 0o777, 0o600)

    def test_cleanup_uses_owned_process_and_port_state_after_webdriver_quit_error(self):
        run = runner.ReactLifecycleRun.__new__(runner.ReactLifecycleRun)
        web = Mock()
        web.quit.side_effect = RuntimeError("WebDriver connection closed")
        process = Mock()
        process.wait.return_value = 0
        run.sessions = [{
            "name": "A",
            "port": 12345,
            "native_port": 12346,
            "process": process,
            "pgid": 12345,
            "start_ticks": 456,
            "web": web,
        }]

        with (
            unittest.mock.patch.object(runner, "group_has_owned_process", side_effect=[True, False, False]),
            unittest.mock.patch.object(runner, "group_wait", return_value=True),
            unittest.mock.patch.object(runner, "port_is_free", return_value=True),
            unittest.mock.patch.object(runner.os, "killpg"),
        ):
            self.assertTrue(run.cleanup())

        self.assertEqual(run.cleanup_diagnostics[0]["webdriver_quit"], "raised")
        self.assertEqual(run.cleanup_diagnostics[0]["webdriver_quit_error_type"], "RuntimeError")
        self.assertFalse(run.cleanup_diagnostics[0]["owned_group_alive"])
        self.assertTrue(run.cleanup_diagnostics[0]["port_free"])

    def test_cleanup_fails_when_owned_process_and_port_remain(self):
        run = runner.ReactLifecycleRun.__new__(runner.ReactLifecycleRun)
        web = Mock()
        process = Mock()
        process.wait.side_effect = runner.subprocess.TimeoutExpired("tauri-driver", 1)
        run.sessions = [{
            "name": "A",
            "port": 12345,
            "native_port": 12346,
            "process": process,
            "pgid": 12345,
            "start_ticks": 456,
            "web": web,
        }]

        with (
            unittest.mock.patch.object(runner, "group_has_owned_process", side_effect=[True, True, True]),
            unittest.mock.patch.object(runner, "group_wait", side_effect=[False, False]),
            unittest.mock.patch.object(runner, "port_is_free", return_value=False),
            unittest.mock.patch.object(runner.os, "killpg"),
        ):
            self.assertFalse(run.cleanup())

        self.assertFalse(run.cleanup_diagnostics[0]["process_reaped"])
        self.assertTrue(run.cleanup_diagnostics[0]["owned_group_alive"])
        self.assertFalse(run.cleanup_diagnostics[0]["port_free"])

    def test_relationship_parser_reads_rendered_profile_text(self):
        self.assertEqual(runner.relationship_state("Peer\nRelationship: Friends\nConnection: online"), "friends")
        self.assertIsNone(runner.relationship_state("Peer\nConnection: online"))

    def test_invitation_delivery_distinguishes_send_from_persist_only(self):
        self.assertEqual(
            runner.invitation_delivery_state("Invitation saved and sent to peer"), "sent"
        )
        self.assertEqual(
            runner.invitation_delivery_state("Invitation saved for peer; transport delivery failed"),
            "failed",
        )
        self.assertIsNone(runner.invitation_delivery_state("Invitation state is already saved"))

    def test_acceptance_delivery_distinguishes_send_from_local_persistence(self):
        self.assertEqual(
            runner.acceptance_delivery_state("Friend request accepted and sent to peer"), "sent"
        )
        self.assertEqual(
            runner.acceptance_delivery_state("Friend request accepted locally; confirmation delivery failed"),
            "failed",
        )
        self.assertIsNone(runner.acceptance_delivery_state("No status"))

    def test_full_revision_and_binary_digests_are_required(self):
        source = "a" * 40
        binary = "b" * 64
        self.assertEqual(runner.validate_sha(source, "source"), source)
        self.assertEqual(runner.validate_sha(binary, "binary"), binary)
        for value in ("a" * 39, "a" * 41, "g" * 64):
            with self.subTest(value=value), self.assertRaises(runner.DriverError):
                runner.validate_sha(value, "digest")

    def test_run_timeout_is_bounded(self):
        self.assertEqual(runner.bounded_timeout(300), 300)
        for value in (0, 59, 901):
            with self.subTest(value=value), self.assertRaises(ValueError):
                runner.bounded_timeout(value)

    def test_webdriver_ports_are_ephemeral_and_unbound(self):
        first = runner.free_loopback_port()
        second = runner.free_loopback_port()
        self.assertGreater(first, 0)
        self.assertGreater(second, 0)
        self.assertNotEqual(first, second)
        self.assertTrue(runner.port_is_free(first))
        self.assertTrue(runner.port_is_free(second))
        self.assertNotIn(first, runner.PROTECTED_PORTS)
        self.assertNotIn(second, runner.PROTECTED_PORTS)

    def test_live_evidence_records_owned_process_and_artifact_mapping(self):
        source = MODULE.read_text(encoding="utf-8")
        for required in (
            '"process_mapping"',
            '"pid"',
            '"process_group"',
            '"webdriver_port"',
            '"native_port"',
            '"data_root"',
            '"executable_sha256"',
        ):
            with self.subTest(required=required):
                self.assertIn(required, source)

    def test_driver_contracts_cover_full_lifecycle_and_restart(self):
        source = MODULE.read_text(encoding="utf-8").lower()
        for required in (
            "friend_request_declined_via_react",
            "friend_request_accepted_via_react",
            "javascript_bypass_rejected_with_blocked_peer",
            "direct_message_started_and_sent",
            "remote_peer_rendered_dm_receipt",
            "profile_updated_through_react",
            "profile_update_persisted_after_restart",
            "blocked_relationship_persisted_after_restart",
            "dm_history_persisted_after_restart",
            "restart_peer(",
            "window.__tauri_internals__.invoke",
            "blocked_peer",
        ):
            with self.subTest(required=required):
                self.assertIn(required, source)
        self.assertIn("h1#identity-title", source)
        self.assertIn("set_timeout(10)", source)
        self.assertIn("free_loopback_port()", source)


    def test_driver_uses_shipped_react_controls_for_profile_and_relationship(self):
        source = MODULE.read_text(encoding="utf-8").lower()
        product = MODULE.parents[2] / "desktop/src/ContactsPanel.tsx"
        ui = product.read_text(encoding="utf-8").lower()
        for label in (
            "accept invitation",
            "refresh",
            "my profile",
            "view peer relationship",
            "refresh relationship",
            "save profile",
        ):
            with self.subTest(ui_label=label):
                self.assertIn(label, ui)
                self.assertIn(label, source)
        self.assertIn('aria-label="peer invitation"', ui)
        self.assertIn('aria-label="generated peer invitation"', ui)
        self.assertIn('article classname="profile-card"', ui)
        self.assertIn("get_peer_profile", ui)
        for forbidden in (
            "boru_send_gui_action",
            "boru_get_gui_snapshot",
            "sqlite3",
            "pending_pairings.json",
            "friend_lifecycle_two_peer.sh",
        ):
            with self.subTest(forbidden=forbidden):
                self.assertNotIn(forbidden, source)


if __name__ == "__main__":
    unittest.main()
