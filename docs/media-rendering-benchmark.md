# Media rendering benchmark harness (prototype)

## What this measures

Run the desktop frontend with `cd desktop && pnpm install --frozen-lockfile && pnpm dev`, then open the printed Vite URL and press **Run benchmark**. The page generates 24 local SVG thumbnails, tests synthetic 640×360 frame rendering with `putImageData` and (where supported) `bitmaprenderer`, and tests a local `canvas.captureStream()` video element. It has no external requests or telemetry. **Copy JSON results** exports browser identity and samples. `pnpm build` typechecks and bundles it.

The harness currently measures only the renderer/frontend side with a deterministic metadata-only IPC stand-in (64 bytes/frame). This is deliberate and prominently disclosed in the UI: no Tauri media IPC command or backend is present yet, so the result is NOT end-to-end IPC evidence, does not test native texture/surface APIs, and must not be used as final per-OS selection. JS heap is reported only where the engine exposes `performance.memory`; long-task counts use `PerformanceObserver` where supported. Video is a single generated local stream frame, not a codec or playback-throughput test. The decoded-frame loop is synchronous and blocks the UI while running; measured p95/long tasks expose that cost.

## Recorded prototype run

Environment: browser automation runtime `HeadlessChrome/145.0.0.0`, Linux x86_64, reported 6 logical cores and 8 GiB device memory. This was the local benchmark browser, **not a DEBSRV desktop/WebView run**. Values are one run and are not portable across machines.

| Workload / method | Items/frames | elapsed ms | throughput | p50 ms | p95 ms | long tasks | JS heap MB | metadata IPC bytes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Thumbnails / `<img>` local SVG gallery | 24 | 82.7 | — | — | — | 0 | 5.3 | 1,536 |
| Synthetic decoded frames / Canvas 2D `putImageData` | 300 | 672.9 | 445.83 fps | 2.200 | 2.400 | 1 | 239.3 | 19,200 |
| Synthetic video / `<video>` + local `captureStream` | 1 | 7.8 | — | — | — | 0 | 239.3 | 64 |
| Synthetic decoded frames / `bitmaprenderer` | 0 | unsupported | — | — | — | — | — | 0 |

The recorded run reports bitmaprenderer unavailable (the harness now exposes the reason directly). Memory is a JS-heap snapshot, not process RSS/GPU memory. IPC byte counts are a fixed envelope estimate, not captured real IPC traffic. The 420 fps is a tight synthetic batch rate, not a real-time claim; the single long task confirms the implementation currently occupies the main thread. Avoid this synchronous loop in production.

## Provisional rendering guidance — not a platform decision

| Target | Status | Provisional candidate | Evidence gap |
|---|---|---|---|
| Linux (WebKitGTK Tauri WebView) | No DEBSRV/Tauri run completed | Use ordinary `<img>` for still thumbnails, `<video>` for encoded playback, Canvas 2D as compatibility fallback for decoded frames | Browser sample above is Chromium, not WebKitGTK; no native surface comparison, real IPC, or memory/RSS capture |
| Windows (WebView2) | Not run | Same web-standard fallback pending benchmark | No Windows host/WebView2 benchmark |
| macOS (WKWebView) | Not run | Same web-standard fallback pending benchmark | No macOS host/WKWebView benchmark |

Do not select native texture/surface over web elements based on these numbers: the harness does not implement those candidates. Final selection requires executing this suite inside each actual Tauri WebView, with the media command/handle transport wired, representative decoded frame pacing and video codec playback, external process memory, and main-thread responsiveness instrumentation. Keep rendering choice provisional until then.

## Reproduction / caveats

- Pin the environment: OS release, Tauri/WebView version, device/CPU/GPU, display scale, power mode, browser/WebView user agent, and whether hardware acceleration is enabled.
- Close competing workloads; run at least 5 trials after one warm-up and report median/p95 across trials. Save the raw exported JSON with the decision record.
- Benchmark the real media IPC path once it exists. Keep payload bytes out of JSON/base64; send only opaque IDs/metadata and stream or resolve bytes through the authorized Rust media service.
- Current prototype is intentionally not a production media transport, codec test, benchmark gate, or support claim.
