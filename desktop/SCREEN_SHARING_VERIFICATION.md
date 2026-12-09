# BRT-053 React/Tauri screen-sharing verification matrix

This matrix distinguishes compile/unit evidence from real desktop runtime acceptance. Build and unit-test success do not establish native capture or remote-input behavior.

| Platform/path | Status | Exact evidence |
|---|---|---|
| Rust Tauri screen-share unit tests | PASS (5 tests) | `rb test --manifest-path desktop/src-tauri/Cargo.toml --lib --features screen-sharing -- screen_share` — 5 passed. Includes decoder cancellation-and-join ordering via a task-drop signal; does not exercise a real Tauri application session. |
| Rust Tauri feature check | PASS | `rb check --manifest-path desktop/src-tauri/Cargo.toml --features screen-sharing` — finished successfully. |
| Rust Tauri build | PASS | `rb build --manifest-path desktop/src-tauri/Cargo.toml --features screen-sharing` — finished successfully. |
| React screen-share focused + full suite | PASS (44 tests total) | `cd desktop && pnpm test` — 13 files, 44 passed, including `src/screen-share.test.tsx` invitation accept/decline, command wiring, frame pull notification, errors, and listener cleanup. Test frame is an explicit fixture used to verify UI plumbing, not live network evidence. |
| React typecheck and production build | PASS | `cd desktop && pnpm typecheck`; `cd desktop && pnpm build` — both passed. |
| Tauri CLI bundle/build invocation | NOT RUN TO COMPLETION | `cd desktop && pnpm tauri build --no-bundle` exceeded the 420s tool timeout; no successful CLI result is claimed. Rust `rb build` above did complete. |
| Linux native Wayland / xdg-desktop-portal / PipeWire capture | NOT RUN | No native two-peer runtime session was performed. |
| Linux X11 capture and remote input | NOT RUN | No native two-peer runtime session was performed. |
| Windows Graphics Capture | NOT RUN | No Windows host/runtime was available for a real session. |
| Rust protocol QUIC/media integration | PASS (1 test) | `rb test --lib --features screen-sharing -- screen_share::protocol::tests::end_to_end_invite_accept_media_decode` — host sends Hello, viewer receives invitation, explicit accept returns over the same QUIC connection, host sends a real encoded TestPatternCapture frame, and production OpenH264 viewer pipeline returns RGBA pixels (640×360). This validates protocol/media path, not the Tauri app/event bridge. |
| Stop/reconnect resource release under real session | NOT RUN | Async local teardown aborts and awaits decoder task completion; app exit uses the same joined async cleanup via Tauri runtime `block_on`. Regression test proves task drop before helper return. No live host/viewer stop, reconnect, or disconnect session was exercised. |

`git diff --check` passed. No PASS is inferred for platform/runtime acceptance from compile-only checks. BRT-053 and BRT-065 remain gated on the stronger owner-approved native/runtime acceptance and BRT-006 thresholds/baseline evidence.


## Follow-up hardening (2026-12-09)

- Added explicit viewer remote-control request and host quality-preset commands; React now exposes both and lets the viewer select an offered resolution instead of hard-coding 1280x720.
- Host metrics notices are forwarded to the UI.
- Viewer decode worker handles are retained and aborted on session teardown; host stop/exit signals and joins the host thread before returning. Rust feature check re-run after these changes; native platform sessions and real Tauri stop/reconnect/disconnect remain NOT RUN.
