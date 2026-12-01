# Notification policy and verification matrix

The notification listener consumes sequenced runtime journal events. Broadcast lag triggers replay from the last processed revision; if the bounded journal has already evicted required events, it emits `boru://notification-reconciliation-required` rather than silently pretending no events were lost. Every candidate emission passes `notification_policy::should_emit_notification`, then `build_payload` applies the preview/privacy policy before the Tauri notification adapter receives it. Clicking routes to the conversation with `openRoom(room, false)`, which loads the conversation but intentionally does not call `mark_read`; normal explicit/visible read behavior remains authoritative.

## Decision matrix

| App/window state | Destination conversation visible | Muted | Followed | Global policy | Notification |
|---|---:|---:|---:|---|---|
| Background/hidden | No | No | No | All | Yes (follow state does not gate ordinary `All` message events) |
| Focused + visible + not minimized | No | No | Yes | All, `notifyWhileFocused=false` | No |
| Focused + visible + not minimized | No | No | No | All, `notifyWhileFocused=false` | No |
| Visible but unfocused | No | No | Yes | All | Yes |
| Hidden or minimized | No | No | Yes | All | Yes |
| Focused + visible + not minimized | No | No | Yes | All, `notifyWhileFocused=true` | Yes |
| Any state | No | Yes | Yes | All | No |
| Background/hidden | No | No | Yes | Muted | No |
| Background/hidden | No | No | Yes | Mentions only | No (fails closed: inbound producer does not classify mentions) |

## Privacy and click checks

- `showPreview: false` (default) produces title `Boru Chat` and body `New message`; message text is not passed to the native payload. With preview enabled, sender and message text are included by policy.
- Native action routing stores opaque conversation/message identifiers against the native notification ID; the visible notification text contains no routing IDs.
- A notification click selects and loads the matching conversation without marking it read. Read transition occurs only through existing visible/explicit UI behavior.
- The native notification daemon's actual rendering/click round-trip is platform-dependent and was not exercised in this build environment; use the manual matrix above on each target desktop OS.

## Reproduction

## Executed evidence

- `cargo test --manifest-path desktop/src-tauri/Cargo.toml --lib`: **40 passed, 0 failed**.
- `cargo test --lib notification_policy`: **4 passed, 0 failed**.
- In `desktop/`, `pnpm exec tsc --noEmit && pnpm test -- --run src/room-view.test.tsx`: **TypeScript passed; 12 test files / 42 tests passed**.
- `git diff --check`: passed.
- Iced GUI compilation and native OS notification daemon display/click round-trip were not exercised; these remain platform/manual verification items.
- If lag exceeds journal retention, notification replay cannot guarantee every alert; the consumer now emits an explicit reconciliation-required event for this bounded-history condition.
