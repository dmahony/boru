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

## Platform and codec verification matrix

This is an Iced/GStreamer player, not an HTML `<video>`/WebView player. The
WebView names below identify requested comparison targets only; Boru does not
currently use WebView2, WebKitGTK, or WKWebView for inline playback. Codec
support comes from the host's installed GStreamer plugins, not the OS webview.
A successful compile or registry probe proves neither stream decoding nor
rendered/audio output.

| Target | Actually exercised here | Codec result | Failure behavior | Status |
| --- | --- | --- | --- | --- |
| Linux / WebKitGTK | DEBSRV remote Rust tests and feature build; no WebKitGTK UI/runtime playback session | No media fixture decode was run in this verification. GStreamer codec availability remains host/plugin-dependent. | Runtime/player errors are surfaced in the video card; download and external open remain available. | Build/tests verified; native codec playback unverified. |
| Windows / WebView2 | No Windows runtime or WebView2 test. Windows is explicitly compiled without `video-playback`; no WebView fallback is claimed. | Not tested; no inline decoder path in this build. | Inline playback unavailable; retain download/external-open path. | Unverified / unsupported. |
| macOS / WKWebView | No macOS runner. The documented macOS path is Rust GStreamer-to-Iced, not WKWebView. | Not tested; release feature matrix currently marks macOS inline playback unsupported/not release-enabled. | No inline playback; download/external open. | Unverified / unsupported in release configuration. |

### Reproducible native test procedure

On each supported target, record OS/build version, Boru revision, GStreamer
version and installed decoder plugin versions. Prepare local, authorized fixtures
for H.264/AAC MP4, H.264 with no audio, VP9/Opus WebM, and an intentionally
unsupported/corrupt file. With `video-playback` enabled where supported, play
each to EOS, seek to 25%, 50%, and 75%, pause/resume, resize, minimize and
restore the app, navigate to another room while playing, then return and play
again. Confirm no audio continues after navigation/minimize according to the
current lifecycle policy, no second player starts, and an unsupported stream
shows the runtime error while download/external open remains usable. Record
actual results per codec rather than infer them from file extension or a
successful `playbin` construction.

For Windows, first confirm the selected build does not enable `video-playback`,
then verify the unavailable message and download/external-open fallback; do not
report this as WebView2 codec testing. For macOS, run the same fixture procedure
only after a supported GStreamer-enabled build exists; separately test any
future WKWebView implementation because it would be a different decoder path.
