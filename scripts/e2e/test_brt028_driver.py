"""Focused safety regressions for the BRT-028 WebDriver harness."""
from __future__ import annotations

import importlib.util
import signal
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

MODULE = Path(__file__).with_name("brt028_driver.py")
spec = importlib.util.spec_from_file_location("brt028_driver", MODULE)
if spec is None or spec.loader is None:
    raise RuntimeError("could not load BRT-028 driver")
runner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)


class BRT028DriverTests(unittest.TestCase):
    def test_onboarding_wait_accepts_fresh_and_existing_profile_selectors(self):
        class Web:
            def __init__(self, heading, body):
                self.heading = heading
                self.body = body

            def execute_script(self, _script):
                return {"heading": self.heading, "body": self.body}

        with tempfile.TemporaryDirectory() as temporary:
            artifacts = Path(temporary)
            fresh = runner.wait_for_onboarding(
                Web("Welcome to Boru", "Display name Create profile"), artifacts, 0.1)
            existing = runner.wait_for_onboarding(
                Web("Choose a profile", "Existing profiles Open profile"), artifacts, 0.1)
        self.assertEqual(fresh["heading"], "Welcome to Boru")
        self.assertEqual(existing["heading"], "Choose a profile")

    def test_onboarding_timeout_persists_dom_evidence(self):
        class Web:
            def execute_script(self, script):
                if "outerHTML" in script:
                    return "<main>Checking profiles...</main>"
                return {"heading": "", "body": "Checking profiles…"}

        with tempfile.TemporaryDirectory() as temporary:
            artifacts = Path(temporary)
            with self.assertRaisesRegex(TimeoutError, "onboarding-dom.json"):
                runner.wait_for_onboarding(Web(), artifacts, 0.01)
            evidence = (artifacts / "onboarding-dom.json").read_text(encoding="utf-8")
            self.assertIn("Checking profiles...", evidence)

    def test_port_allocator_returns_distinct_ephemeral_ports(self):
        first = runner.unused_tcp_port()
        second = runner.unused_tcp_port()
        self.assertGreater(first, 0)
        self.assertGreater(second, 0)
        self.assertNotEqual(first, second)

    def test_teardown_escalates_and_reaps_only_owned_process_group(self):
        with tempfile.TemporaryDirectory() as temporary:
            driver = runner.Driver(Path(temporary))
            ready = Path(temporary) / "ready"
            proc = driver.spawn(
                ["python3", "-c", "import pathlib,signal,time; signal.signal(signal.SIGTERM, signal.SIG_IGN); pathlib.Path(%r).write_text('ready'); time.sleep(60)" % str(ready)],
                name="stubborn test child")
            deadline = time.monotonic() + 3
            while not ready.exists() and time.monotonic() < deadline:
                time.sleep(0.01)
            self.assertTrue(ready.exists(), "test child did not finish installing its SIGTERM handler")
            started = time.monotonic()
            driver.teardown()
            self.assertLess(time.monotonic() - started, 2 * runner.PROCESS_STOP_TIMEOUT + 1)
            self.assertIsNotNone(proc.poll())
            self.assertEqual(proc.returncode, -signal.SIGKILL)

    def test_teardown_leaves_unowned_process_untouched(self):
        with tempfile.TemporaryDirectory() as temporary:
            driver = runner.Driver(Path(temporary))
            proc = subprocess.Popen(
                ["python3", "-c", "import time; time.sleep(60)"], start_new_session=True)
            try:
                driver.teardown()
                self.assertIsNone(proc.poll())
            finally:
                proc.terminate()
                proc.wait(timeout=3)


if __name__ == "__main__":
    unittest.main()
