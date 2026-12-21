import importlib.util
from pathlib import Path
import unittest

MODULE = Path(__file__).with_name("friend_lifecycle_driver.py")
spec = importlib.util.spec_from_file_location("friend_lifecycle_driver", MODULE)
if spec is None or spec.loader is None:
    raise RuntimeError("could not load friend lifecycle driver")
runner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)

class FakeWeb:
    def __init__(self, present): self.present = present
    def execute_script(self, _script, selector): return selector in self.present

class FriendRunnerTests(unittest.TestCase):
    def test_required_controls_fail_closed(self):
        with self.assertRaisesRegex(RuntimeError, "Accept"):
            runner.require_controls(FakeWeb(set()))
    def test_required_controls_all_present(self):
        runner.require_controls(FakeWeb(set(runner.REQUIRED_CONTROLS.values())))
    def test_bypass_requires_explicit_rejection(self):
        class Web:
            def execute_async_script(self, *_args): return {"accepted": False, "error": "rejected"}
        runner.assert_bypass_rejected(Web(), "peer")
        class Accepted:
            def execute_async_script(self, *_args): return {"accepted": True}
        with self.assertRaises(AssertionError): runner.assert_bypass_rejected(Accepted(), "peer")

if __name__ == "__main__": unittest.main()
