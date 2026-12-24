# Inline video lifecycle policy

Boru's inline player uses the chat log's existing virtualized window as its
viewport signal. The window includes 800 px of overscan, so an active card is
considered nearby while it is visible or close enough to be rendered during
normal scrolling. No decoder is created for a card merely because it enters
this window; playback is still started only by the card's explicit Play action.

When the active card leaves the overscanned window, playback is paused
immediately. Audio-only background playback is not supported. The player is
kept warm for 10 seconds to absorb rapid scrolls, then dropped so GStreamer
resources are released. The attachment path is never modified or deleted.

Before dropping the player, Boru records its current position in lightweight
UI state. Pressing Play again creates a decoder only on demand and seeks to
that position after loading. Explicit close, room switching, room deletion,
and application teardown use the existing stop path, which pauses and drops
the player without retaining a resume entry.

The existing virtualized chat renderer continues to build only its overscanned
range, so chats with many video attachments do not allocate players until a
user activates one.

## Decoder/source capability assumptions

Inline playback is a native Rust/GStreamer pipeline (`playbin` → decodebin →
`videoconvert` → bounded `appsink` frames rendered by Iced), not an HTML `<video>`
source. A local attachment must pass the existing managed-path/content-hash
verification before its file URI is opened. The runtime probe checks the linked
GStreamer core elements only; it cannot promise that a particular file's codec
is installed. Codec selection is performed at open time by GStreamer, and its
pipeline error is surfaced to the player error UI.

| Host | Inline source/decoder path | Capability assumption |
| --- | --- | --- |
| Linux (WebKitGTK is not the playback surface) | Rust GStreamer pipeline and Iced-rendered frames | `video-playback` build plus GStreamer core and per-file codec/decode plugins at runtime. |
| macOS (WKWebView is not the playback surface) | Rust GStreamer pipeline and Iced-rendered frames | Same requirement; WKWebView's native codec set is not assumed or consulted. |
| Windows (WebView2 is not the playback surface) | Not currently compiled; no WebView2 source fallback | `video-playback` excludes the GStreamer dependencies/player on Windows. Download the attachment and open it in a system player. |

There is no cross-platform codec guarantee: the installed GStreamer plugin set
and licensing/package choices vary by distributor. If the runtime or a codec is
missing, the actionable recovery is to install/enable the platform's GStreamer
runtime and appropriate decoder plugins (where that target includes the Rust
player), restart Boru, or use Download → external open. WebView codec support
must not be represented as inline playback support.

## Teardown and uniqueness

`PlaybackCoordinator` keys each player by conversation, message, and attachment
and admits only one active key. Repeated Play for the active key is idempotent;
starting another key returns the old key for pause/release. The Iced application
owns one `InlineVideoSession`, so there is one decoder pipeline/playback worker
for that active key, not one loop per rendered card. Pausing retains the same
session; leaving the overscanned viewport pauses immediately and drops the
session after the documented ten-second grace period. Explicit stop, room
switch/delete, and app teardown drop the session immediately and clear its
coordinator key. Navigation/room changes must use this stop path so the pipeline
and appsink worker are dropped; the verified source attachment itself is never
removed.
