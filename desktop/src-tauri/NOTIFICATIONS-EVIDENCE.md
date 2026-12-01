# Notification policy and verification matrix

The Rust inbound consumer subscribes to the runtime's `UiEvent::InboundMessage` broadcast (the same runtime event source as unread projections); it does not poll persisted messages. Every candidate emission passes `notification_policy::should_emit_notification`, then `build_payload` applies the preview/privacy policy before the Tauri notification adapter receives it. Clicking routes to the conversation with `openRoom(room, false)`, which loads the conversation but intentionally does not call `mark_read`; normal explicit/visible read behavior remains authoritative.

## Decision matrix

| App/window state | Destination conversation visible | Muted | Followed | Global policy | Notification |
|---|---:|---:|---:|---|---|
| Background/hidden | No | No | Yes | All | Yes |
| Foreground/visible | No | No | Yes | All | No (`notify_while_visible` is false) |
| Foreground/visible | Yes | No | Yes | All | No |
| Background/hidden | No | Yes | Yes | All | No |
| Background/hidden | No | No | No | All | No |
| Background/hidden | No | No | Yes | Muted | No |
| Background/hidden | No | No | Yes | Mentions only | No (fails closed: inbound producer does not classify mentions) |

## Privacy and click checks

- `showPreview: false` (default) produces title `Boru Chat` and body `New message`; message text is not passed to the native payload. With preview enabled, sender and message text are included by policy.
- Native action routing stores opaque conversation/message identifiers against the native notification ID; the visible notification text contains no routing IDs.
- A notification click selects and loads the matching conversation without marking it read. Read transition occurs only through existing visible/explicit UI behavior.
- The native notification daemon's actual rendering/click round-trip is platform-dependent and was not exercised in this build environment; use the manual matrix above on each target desktop OS.

## Reproduction

## Executed evidence

- `rb test --manifest-path desktop/src-tauri/Cargo.toml --lib`: **39 passed, 0 failed** (Tauri library suite, including persisted unread and inbound-event tests).
- `rb test --lib notification_policy`: **4 passed, 0 failed** (privacy payload, foreground/background, mute/follow, and read-transition policy).
- In `desktop/`, `pnpm exec tsc --noEmit && pnpm test -- --run src/room-view.test.tsx`: **TypeScript passed; 12 test files / 42 tests passed**, including a notification-route test that asserts the correct room opens without `mark_read`.
- `git diff --check`: passed.
- `rb check --features gui --bin boru` and a subsequent combined core policy test invocation exited 255 without a Cargo diagnostic after initial dependency output; these are not counted as passes. The Iced GUI check therefore remains unverified in this run.
- No native OS notification daemon display/click round-trip was exercised. Test it manually on each target desktop OS, checking hidden/foreground, muted/unfollowed, preview disabled/enabled, and that unread count remains unchanged immediately after notification click.