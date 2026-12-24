#!/usr/bin/env python3
"""Endpoint-correlated live membership verification after native Accept.

This module deliberately accepts already-launched peers and an already-created
WebDriver; it never treats disk state or snapshot revisions as membership proof.
"""
from __future__ import annotations

try:
    from .brt057_peer_driver import _endpoint_owned, _json_line_call
    from .brt057_native_acceptance import room_fingerprint, observe_accept
except ImportError:  # Direct execution from scripts/e2e.
    from brt057_peer_driver import _endpoint_owned, _json_line_call
    from brt057_native_acceptance import room_fingerprint, observe_accept


def _successful_result(value: object) -> dict:
    if not isinstance(value, dict):
        raise ValueError("owner status response unavailable")
    # MCP may wrap the application payload in its JSON-RPC result envelope.
    result = value.get("result", value)
    if not isinstance(result, dict) or value.get("error") is not None:
        raise ValueError("owner status response unavailable")
    return result


def verify_live_accept(owner_port: int, recipient_port: int, owner_process,
                       recipient_process, webdriver, target_room_id: str) -> dict:
    """Click the native Accept UI only after endpoint checks, then verify live count."""
    if owner_port == recipient_port:
        raise ValueError("peer endpoints are not distinct")
    if not _endpoint_owned(owner_port, owner_process):
        raise ValueError("owner endpoint correlation failed")
    if not _endpoint_owned(recipient_port, recipient_process):
        raise ValueError("recipient endpoint correlation failed")

    # Source-side Iced owner read APIs are consulted, strictly read-only.
    owner_node = _successful_result(_json_line_call(owner_port, "boru_get_node_status"))
    owner_room = _successful_result(_json_line_call(owner_port, "boru_get_room_status"))
    if not owner_node or not owner_room:
        raise ValueError("owner read APIs returned no status")

    observed = observe_accept(webdriver, room_fingerprint(target_room_id))
    if observed.get("driver_accept_actions") != 1:
        raise ValueError("native Accept action not confirmed")
    return {
        "owner_endpoint_verified": True,
        "recipient_endpoint_verified": True,
        "owner_node_status_read": True,
        "owner_room_status_read": True,
        "driver_accept_actions": 1,
        "before_participant_count": observed["before_participant_count"],
        "after_participant_count": observed["after_participant_count"],
        "membership_transition": observed["membership_transition"],
        "room_fingerprint": room_fingerprint(target_room_id),
    }
