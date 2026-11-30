# Tauri OS notification manual verification

Run on a desktop with OS notifications enabled and a second Boru peer available:

1. With the main window hidden/minimized and a conversation unmuted, send an inbound text message. Confirm one OS notification appears. Click it; confirm Boru restores/focuses and opens the matching conversation/message without marking it read just because the notification arrived.
2. Repeat while the window is visible/focused. Confirm no notification is emitted (the current policy deliberately defaults `notify_while_visible` to false). Repeat with the destination conversation active; it must remain suppressed.
3. Turn off `show_preview` for the destination conversation (default). Send text containing a unique secret phrase and a known conversation/message identifier. Confirm the visible notification is exactly generic (`Boru Chat` / `New message`) and contains neither phrase nor identifiers. Turn preview on and confirm sender/body may be shown.
4. Mute the conversation and repeat; confirm suppression. Set global notification policy to `muted`; confirm suppression. `mentions_only` currently fails closed for ordinary inbound messages because this producer has no mention classification.
5. Click a notification for a second conversation and verify the exact destination/message, then click a stale notification after removing its conversation and verify the app remains stable.

The click callback correlates the plugin's native integer notification ID to the stable snake_case `{conversation_id,message_id,notification_id}` payload in Rust memory, then emits `boru://notification-clicked` to React. Runtime OS delivery/click behavior requires manual testing on each target OS; Cargo checks alone do not exercise platform notification daemons.
