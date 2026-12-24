import unittest
from unittest.mock import patch

import scripts.e2e.brt057_membership_driver as driver


class Proc:
    pass


class MembershipDriverTests(unittest.TestCase):
    @patch.object(driver, "observe_accept", return_value={
        "driver_accept_actions": 1,
        "before_participant_count": 1,
        "after_participant_count": 2,
        "membership_transition": True,
    })
    @patch.object(driver, "_json_line_call", return_value={"status": "ok"})
    @patch.object(driver, "_endpoint_owned", return_value=True)
    def test_correlates_both_endpoints_and_reports_live_transition(self, owned, mcp, click):
        result = driver.verify_live_accept(41001, 41002, Proc(), Proc(), object(), "private-room-id")
        self.assertEqual(owned.call_count, 2)
        self.assertEqual([call.args[1] for call in mcp.call_args_list],
                         ["boru_get_node_status", "boru_get_room_status"])
        click.assert_called_once()
        self.assertEqual(result["before_participant_count"], 1)
        self.assertEqual(result["after_participant_count"], 2)
        self.assertTrue(result["membership_transition"])
        self.assertNotIn("private-room-id", repr(result))

    @patch.object(driver, "_endpoint_owned", return_value=False)
    def test_does_not_click_when_endpoint_not_correlated(self, owned):
        with patch.object(driver, "observe_accept") as click:
            with self.assertRaisesRegex(ValueError, "owner endpoint"):
                driver.verify_live_accept(41001, 41002, Proc(), Proc(), object(), "room")
            click.assert_not_called()

    def test_event_revision_is_not_reported_as_an_accept_action_count(self):
        # Observer's event cursor is deliberately unrelated to the successful
        # native click count; only observe_accept's driver action is published.
        with (patch.object(driver, "_endpoint_owned", return_value=True),
              patch.object(driver, "_json_line_call", return_value={"status": "ok"}),
              patch.object(driver, "observe_accept", return_value={
                  "driver_accept_actions": 1,
                  "before_participant_count": 0,
                  "after_participant_count": 1,
                  "membership_transition": True,
                  "event_revision": 987654,
              })):
            result = driver.verify_live_accept(41001, 41002, Proc(), Proc(), object(),
                                               "private-room-id")
        self.assertEqual(result["driver_accept_actions"], 1)
        self.assertNotIn("event_revision", result)
        self.assertTrue(result["membership_transition"])
        self.assertNotIn("private-room-id", repr(result))

    def test_membership_observer_failure_does_not_claim_a_transition(self):
        with (patch.object(driver, "_endpoint_owned", return_value=True),
              patch.object(driver, "_json_line_call", return_value={"status": "ok"}),
              patch.object(driver, "observe_accept", side_effect=RuntimeError("observer failed"))):
            with self.assertRaisesRegex(RuntimeError, "observer failed"):
                driver.verify_live_accept(41001, 41002, Proc(), Proc(), object(), "room")


if __name__ == "__main__":
    unittest.main()
