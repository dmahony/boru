"""Tests for safe native invitation acceptance observation."""
import importlib.util
from pathlib import Path
import sys
import types
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).with_name("brt057_native_acceptance.py")
spec = importlib.util.spec_from_file_location("brt057_native_acceptance", SCRIPT)
helper = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helper)


class NativeAcceptanceTests(unittest.TestCase):
    def setUp(self):
        self.room_id = "private-room-id"
        self.fingerprint = helper.room_fingerprint(self.room_id)

    def test_click_targets_real_accept_button_and_counts_after_success(self):
        by = types.ModuleType("selenium.webdriver.common.by")
        by.By = types.SimpleNamespace(XPATH="xpath")
        modules = {name: types.ModuleType(name) for name in (
            "selenium", "selenium.webdriver", "selenium.webdriver.common")}
        modules["selenium.webdriver.common.by"] = by
        class Button:
            def click(self):
                self.did_click = True
        class WebDriver:
            def find_element(self, strategy, selector):
                self.lookup = (strategy, selector)
                return Button()
        web = WebDriver()
        with patch.dict(sys.modules, modules):
            self.assertEqual(helper.click_accept(web), 1)
        self.assertEqual(web.lookup, ("xpath", "//button[normalize-space()='Accept invitation']"))

    def test_failed_click_is_not_counted(self):
        by = types.ModuleType("selenium.webdriver.common.by")
        by.By = types.SimpleNamespace(XPATH="xpath")
        modules = {name: types.ModuleType(name) for name in (
            "selenium", "selenium.webdriver", "selenium.webdriver.common")}
        modules["selenium.webdriver.common.by"] = by
        class Button:
            def click(self):
                raise RuntimeError("click failed")
        class WebDriver:
            def find_element(self, *_):
                return Button()
        with patch.dict(sys.modules, modules), self.assertRaisesRegex(RuntimeError, "click failed"):
            helper.click_accept(WebDriver())

    def test_snapshots_bracket_click_and_only_redacted_fields_escape(self):
        class Button:
            def click(inner):
                web.calls.append("click")
        class WebDriver:
            def __init__(self):
                self.calls = []
                self.n = 0
            def execute_async_script(self, script):
                self.assert_snapshot = "get_app_snapshot" in script
                self.calls.append("snapshot")
                self.n += 1
                return {"snapshot": {"rooms": [
                    {"id": self.room_id, "participant_count": self.n - 1},
                    {"id": "other-private-room", "participant_count": 99},
                ]}, "cursor": {"revision": 900 + self.n},
                    "identity": {"id": "private-identity"}}
            def find_element(self, *_):
                self.calls.append("find")
                return Button()
        web = WebDriver()
        web.room_id = self.room_id
        by = types.ModuleType("selenium.webdriver.common.by")
        by.By = types.SimpleNamespace(XPATH="xpath")
        modules = {name: types.ModuleType(name) for name in (
            "selenium", "selenium.webdriver", "selenium.webdriver.common")}
        modules["selenium.webdriver.common.by"] = by
        with patch.dict(sys.modules, modules):
            result = helper.observe_accept(web, self.fingerprint)
        self.assertEqual(web.calls, ["snapshot", "find", "click", "snapshot"])
        self.assertTrue(web.assert_snapshot)
        self.assertEqual(result, {"driver_accept_actions": 1,
                                  "before_participant_count": 0,
                                  "after_participant_count": 1,
                                  "membership_transition": True})
        self.assertNotIn("identity", str(result))
        self.assertNotIn(self.room_id, str(result))

    def test_select_existing_profile_opens_the_profile_and_reports_it(self):
        by = types.ModuleType("selenium.webdriver.common.by")
        by.By = types.SimpleNamespace(XPATH="xpath")
        modules = {name: types.ModuleType(name) for name in (
            "selenium", "selenium.webdriver", "selenium.webdriver.common")}
        modules["selenium.webdriver.common.by"] = by

        class Button:
            def click(self):
                self.clicked = True

        class WebDriver:
            def __init__(self):
                self.lookups = []
                self.button = Button()

            def find_elements(self, strategy, selector):
                self.lookups.append((strategy, selector))
                if "Open profile" in selector:
                    return [self.button]
                return []

        web = WebDriver()
        with patch.dict(sys.modules, modules):
            self.assertEqual(helper.select_existing_profile(web, timeout=1), 1)
        self.assertTrue(web.button.clicked)
        self.assertEqual(web.lookups[0],
                         ("xpath", "//button[normalize-space()='Open profile']"))

    def test_select_existing_profile_is_a_noop_when_the_workspace_is_active(self):
        by = types.ModuleType("selenium.webdriver.common.by")
        by.By = types.SimpleNamespace(XPATH="xpath")
        modules = {name: types.ModuleType(name) for name in (
            "selenium", "selenium.webdriver", "selenium.webdriver.common")}
        modules["selenium.webdriver.common.by"] = by

        class WebDriver:
            def find_elements(self, strategy, selector):
                if "Accept invitation" in selector:
                    return [object()]
                return []

        with patch.dict(sys.modules, modules):
            self.assertEqual(helper.select_existing_profile(WebDriver(), timeout=1), 0)

    def test_select_existing_profile_times_out_without_a_profile_control(self):
        by = types.ModuleType("selenium.webdriver.common.by")
        by.By = types.SimpleNamespace(XPATH="xpath")
        modules = {name: types.ModuleType(name) for name in (
            "selenium", "selenium.webdriver", "selenium.webdriver.common")}
        modules["selenium.webdriver.common.by"] = by

        class WebDriver:
            def find_elements(self, *_):
                return []

        with patch.dict(sys.modules, modules), self.assertRaises(TimeoutError):
            helper.select_existing_profile(WebDriver(), timeout=0.3)

    def test_snapshot_failure_stops_before_click(self):
        class WebDriver:
            def execute_async_script(self, _):
                return None
        with self.assertRaisesRegex(ValueError, "snapshot unavailable"):
            helper.observe_accept(WebDriver(), self.fingerprint)

    def test_invalid_or_ambiguous_counts_are_rejected(self):
        for rooms in ([], [{"id": self.room_id, "participant_count": True}],
                      [{"id": self.room_id, "participant_count": 1},
                       {"id": self.room_id, "participant_count": 2}]):
            with self.subTest(rooms=rooms), self.assertRaises(ValueError):
                helper.participant_count({"snapshot": {"rooms": rooms}}, self.fingerprint)


if __name__ == "__main__":
    unittest.main()
