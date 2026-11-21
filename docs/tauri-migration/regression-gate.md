# Pre-migration regression baseline

## Provenance and reproducibility

Baseline checkout: `/home/dan/boru-baseline-92b32603` on DEBSRV, commit `92b32603e684850813ad99b44a426f07af20defe` (2026-11-21). Run builds only on DEBSRV via `ssh debsrv`; use its non-interactive PATH for `cargo`, `rustc`, and `just`. The original multi-check transcript is preserved verbatim in [`../../artifacts/brt-004/baseline/regression-gate-run.log`](../../artifacts/brt-004/baseline/regression-gate-run.log). A focused reconnect test rerun's combined terminal output is in [`../../artifacts/brt-004/baseline/reconnect-recovery-rerun-combined.log`](../../artifacts/brt-004/baseline/reconnect-recovery-rerun-combined.log). The original log contains the check output and explicit exit markers; stdout/stderr were not separately redirected. No source/configuration changes were made for this baseline.

Commands below assume `cd /home/dan/boru-baseline-92b32603` on DEBSRV.

| Check / exact command | Exit | Result |
|---|---:|---|
| `cargo fmt --all -- --check` | 1 | Existing rustfmt diffs; see raw transcript. |
| `just ci-gui` | 101 | GUI check and Clippy stages completed; GUI tests failed (details below). Clippy ran as `cargo clippy --features gui --bin boru`, exit 0 with warnings. The `just ci-gui` recipe runs `cargo test --features gui`. |
| `cargo test --features gui` (inside `just ci-gui`) | 101 | First test target: 3007 passed, 0 failed, 3 ignored. GUI test target: 1804 passed, 6 failed, 2 ignored. |
| `cargo test --features gui,net,test-utils --test test_storage_integration` | 0 | 15 passed, 0 failed. |
| `cargo test --features gui,net,test-utils --test test_sync_after_downtime` | 0 | 9 passed, 0 failed. |
| `cargo test --test test_reconnect_recovery` | 101 | Cargo refused to build: target requires `net` and `test-utils`; not a test failure. This was the originally documented invocation. |
| `cargo test --features gui,net,test-utils --test test_reconnect_recovery` | 0 | Focused rerun on the same baseline checkout: 32 passed, 0 failed, 0 ignored (22.34s). |

## Failure and skip inventory

The six GUI test failures occurred at the pinned baseline SHA and are classified as pre-existing relative to migration work:

1. `cargo test --features gui` — `app::tests::file_sharing_dashboard_uses_type_role_roles`: panic in `src/bin/boru/app.rs:20939`, byte range `248103..3198`.
2. `cargo test --features gui` — `app::tests::font09_display_names_use_plex_or_figtree_not_mono`: same panic at `app.rs:20939`, byte range `101958..553`.
3. `cargo test --features gui` — `app::tests::home_compact_headers_are_wired_to_content_width`: `app.rs:21659`, assertion “mesh card must use the compact header flag”.
4. `cargo test --features gui` — `app::tests::home_long_technical_text_wraps_at_glyph_level`: `app.rs:21421`, assertion “mesh status detail must be width-Fill so it wraps”.
5. `cargo test --features gui` — `app::tests::home_rail_descriptions_wrap_naturally_not_truncated_or_clipped`: `app.rs:21359`, assertion “recent-activity descriptions must wrap”.
6. `cargo test --features gui` — `app::tests::online_peer_rows_carry_live_presence`: endpoint `online()` timed out after 15s; classify as environment/network-dependent, not a confirmed code regression.

Skips: the `cargo test --features gui` targets reported 3 ignored and 2 ignored respectively. The raw test output does not provide reasons for these ignores; names/reasons should be obtained from test attributes or `-- --list` before treating them as intentional. The successful focused suites reported no ignored tests. The unfeatured reconnect invocation is a command/feature mismatch, not a skipped test; the feature-corrected rerun passed.

## Targeted E2E status

The live two-peer GUI messaging + delivery acknowledgement + restart persistence smoke was **not executed** in this build-server run. DEBSRV did not provide a live GUI peer host for that procedure. Use the repository's `docs/two-peer-messaging-persistence-smoke.md` as the operator procedure when two GUI peers are available; pass requires bidirectional normal-message receipt with Delivered acknowledgement and message history surviving restart using the same data directory. This remains unverified baseline evidence, not a pass.

## Gate recommendation

Run the checks on DEBSRV against the exact candidate commit and retain the complete logs with the commit SHA. Require formatting, `just ci-gui`'s GUI compile/Clippy stages, and focused storage/sync/reconnect tests to pass. Track the six GUI failures above as known baseline failures, but fail the gate if their identities/count increase or any new test fails. Do not waive the network-dependent presence test silently: rerun with connectivity and report its outcome. Run the documented two-peer GUI smoke before migration releases; retain its redacted evidence separately. `just ci-gui` currently exits nonzero due to the known GUI failures despite successful preceding stages, so the gate must report stages separately rather than label the recipe wholly passing.
