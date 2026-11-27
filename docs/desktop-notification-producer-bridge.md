# Desktop notification producer bridge

This document is the contract for the Tauri OS-notification adapter. The adapter consumes the existing sequenced UI-event stream and applies policy in Rust; it must not add a second event bus or make notification decisions in JavaScript.

## Events

Events are published by `DesktopRuntime::publish_ui_event` (the room-ingest publisher uses the same journal and sequenced broadcaster). Sequence numbers and the runtime-scoped cursor are authoritative; reconnecting clients should call `replay_ui_events` from their last cursor and reconcile with `get_app_snapshot`.

| Event | Payload | Meaning |
| --- | --- | --- |
| `MessageInserted` | `message_id: u64` | A message row has committed to the message store. Resolve its conversation and sender/content via the read-only message-history IPC; do not put message text in the notification event. |
| `DeliveryStateChanged` | `message_id: u64`, `state` | A persisted outbound delivery state changed. This is not an inbound-notification trigger. |
| `ConversationChanged` | `conversation_id: [u8; 32]` | Conversation metadata/activity changed; refresh the snapshot. |
| `UnreadChanged` | `room_id: [u8; 32]`, `unread_count: u32` | Durable unread count changed. |

The room-ingest path deduplicates verified signed frames, persists the message and unread state, then publishes `MessageInserted`, `ConversationChanged`, and (when changed) `UnreadChanged`. A persistence failure publishes none of these events. Outbound messages enter the same message store before the send command returns; adapter consumers should treat only incoming `MessageInserted` rows as candidates for an OS alert.

## Policy inputs

* **Global notification preference:** `get_settings` / `update_settings` exposes `notification_policy` (`all`, `mentions_only`, `muted`) from persisted `DesktopPreferences` (`desktop_preferences_v1`). The legacy/default value is `all`.
* **Per-conversation mute:** not currently represented in `ConversationEntry`, `AppSnapshot`, or `UiPreferences`; therefore no per-conversation mute value is available in this bridge yet.
* **Follow/participating state:** use the durable conversation catalog (`ConversationStore`) to determine whether a conversation is active/archived. The current `AppSnapshot` exposes rooms and direct messages but not an explicit follow boolean; it is not equivalent to OS window focus.
* **Window visibility/focus:** native Tauri window lifecycle owns visibility/focus. `UiPreferences` stores geometry and navigation restoration preferences, not live focus. The current snapshot does not expose a focus bit; consumers must treat this as unknown rather than infer focus from `active_conversation_id`.

The latter three inputs are intentionally identified as unavailable rather than guessed from unrelated state. Before enabling notification decisions that depend on them, extend the persisted conversation/preferences model and snapshot with explicit read-only fields and tests; preserve existing settings through defaults/forward-only schema evolution.

## Ordering and replay

`replay_ui_events` and `subscribe_sequenced_ui_events` share the runtime event journal. A consumer should establish the sequenced subscription, fetch a snapshot with its revision watermark, replay from the returned cursor, then process later sequence numbers in order. Ignore duplicate sequences and refresh state on a gap. Event payloads are intentionally metadata-only: do not include message body, secrets, or peer-private content.
