# BRT-057 native ingress acceptance summary — R3

**Overall disposition: BLOCKED / NOT ACCEPTED.** Historical isolated runs verified cold URI after explicit profile selection, warm URI confirmation/cancel, `.boru-invite` OS-open/drop, and aggregate adversarial batches; explicit Accept persisted authorization but did not establish membership. This continuation reran focused parser/staging/frontend checks and rebuilt the exact DEBSRV task snapshot. Required live membership-after-Accept, CLI open→ticket→join, and direct per-input native hostile/replay state readback remain unverified; separate Reject and installed-DEB execution are not acceptance gates.

## Continuation recheck (2026-12-06)

| Evidence item | Result | Evidence |
|---|---|---|
| Shared acceptance worktree | Rechecked; preserved | `wt/t_d69d3ede`, HEAD `f118ade5bc964b197f71effc715e5951209af398`; status contains the existing ledger modification and these two untracked handoff documents; no commit. No competing process held the ledger at probe time. |
| Current isolated desktop | PASS (readiness/provenance only) | DEBSRV run10 process PID `3003615`, `DISPLAY=:87`; window `2097155` title `Boru`, PID-owned; exact artifact SHA-256 `35d56db42fdfd680e6f48ffdfe115b20530f29c39feb6ccdba1ff677f98e5f67`; HOME/XDG/log paths are under run10; key file permissions `0600`. This does not prove invitation event delivery or state behavior. |
| Safe fixture and decision-state observer | PARTIAL PASS (warm URI only) | A recipient-public-key-bound fixture writer and safe observer were used in isolated runs15/16. The run16 writer passed with 11 protected fixtures; run15 recorded one native event and staged-state 0→1. No recipient secret was read or exported. |
| Native event/action counts in this continuation | PARTIAL | Run15: URI 1 dispatch / 1 native event / 1 staged invitation / 1 confirmation dialog; room count 0→0. File-open 0; window-drop 0; confirm 0; reject 0; cancel 0. |
| Runtime log secrecy after events | PARTIAL (bounded scan) | Run15 event-time scan covered 3 non-empty log files / 87,684 bytes; 0 invitation-ticket marker matches and 0 secret-assignment marker matches. Full matrix/logging coverage remains blocked. |
| Actual CLI `open`/`join` round trip | BLOCKED / NOT RUN | 0 open attempts, 0 join attempts, 0 verified round trips; prior help probes are not behavior checks. |

The exact remaining safe flows are in `TEST_SCRIPT.md` §§1–6. Preserve run10 as-is; use a fresh isolated root/display for remaining tests. The fixture/event-observer prerequisite is now met for a warm URI only; cold-start, file/drop, adversarial, decision-side-effect, full log, and CLI checks remain. Overall remains **BLOCKED / NOT ACCEPTED**.

| Evidence item | Result | Evidence |
|---|---|---|
| Worktree state | Verified; no commit | `wt/t_d69d3ede`, HEAD `f118ade5bc964b197f71effc715e5951209af398`; initial status showed only existing ledger edit; no local process held the ledger. |
| DEBSRV run7 readiness/isolation | Insufficient; BLOCKED | Read-only recheck exit 0. PID-file value 2871556 reported as `dbus-run-sessio`; :84 visible-window count 3 not attributed; data dir mode 755 with one file; app.log 16,074 bytes. No identity or safe-log audit established. Not used. |
| Tauri staging unit tests | PASS (unit scope only) | `cargo test --manifest-path desktop/src-tauri/Cargo.toml --lib invitation_staging -- --nocapture` — exit 0; 2 passed, 0 failed, 0 ignored, 42 filtered. |
| Valid cold/warm URI native delivery | BLOCKED | 0 events attempted; 0 delivery evidence. |
| `.boru-invite` open/drop | BLOCKED | 0 file-open events; 0 window-drop events. |
| Malformed/legacy/wrong-recipient native cases | BLOCKED | 0 new native events. Earlier malformed launcher timeouts remain unconfirmed and are not rejection proof. |
| Confirm/reject/cancel side effects | BLOCKED | No UI action or before/after room/member comparison. |
| Event-time secret/log audit | BLOCKED | No invitation event; raw logs not read or copied. |
| Native manual procedure | Ready for follow-up | `TEST_SCRIPT.md` in repository root. |
| Whitespace check | PASS | `git diff --check` exit 0 after ledger update. |

No ticket payload, private-key value, message content, or full peer identity is included in the evidence record. Protected disposable invitation fixtures were created for runs15/16. Existing ledger sections were retained. Use a new isolated DEBSRV root/display for remaining cases; do not inject into the preserved run10 profile or reuse completed runs15/16 as live targets.

## Native warm-URI execution (2026-12-07)

- **Build/test:** On `wt/t_d69d3ede` at HEAD `f118ade5bc964b197f71effc715e5951209af398`, the DEBSRV Tauri library suite passed 45/45 tests and the custom-protocol debug build exited 0. Artifact SHA-256: `21a5d1b029a08f7e583d0aa8e20bd20083384761c4bba83d843af14eaea9d926`. Local and synced hashes match for `src/invitation_ingress.rs`, `desktop/src-tauri/src/tests/invitation_staging.rs`, `desktop/src-tauri/src/lib.rs`, and `desktop/src-tauri/capabilities/main.json`.
- **Fixture:** The run16 public-key-bound fixture generator passed 1 test (0 failed; 3,059 filtered) and produced 11 protected files. Run15 contained its own protected `valid.uri` (565 bytes, mode 0600), `valid.boru-invite` (542 bytes, mode 0600), and profile `secret_key.txt` (65 bytes, mode 0600). No secret or fixture payload was printed.
- **Dispatch and event:** Run15 used `/media/4TBA/boru-build/brt057-run15`, display `:92`, and the isolated `boru-run15.desktop` URI association. The exact app PID was 4039460. `xdg-open` exit 0; `manual_listener_registered=true`; `native_event_observed=true`; event count 1; listener error empty; dialog title `Join this room?`.
- **State read-back:** staged invitations 0→1 (short room fingerprint `d855b5e21d`); room count 0→0. No decision action was taken, so this proves staging/no pre-confirm room creation only—not acceptance, rejection, cancellation, or membership behavior.
- **Sanitized log audit:** 3 log files / 87,684 bytes, 0 invitation-ticket markers, 0 secret-assignment markers. Only counts were emitted; no raw log line was copied.
- **Disposition:** warm valid URI delivery and state observation are verified. Cold URI, file-open/drop, adversarial and duplicate cases, decision-side-effect comparisons, full log coverage, and CLI round trips remain blocked. Overall acceptance remains **BLOCKED / NOT ACCEPTED**.

## Preserved warm-URI artifact provenance (2026-12-07)

- The recovered DEBSRV run15 observer artifact is `/media/4TBA/boru-build/brt057-run15/observer-result.json` (339 bytes, mode 0600, SHA-256 `91d92c82c1f7adac82e3ee531ad0bf46b3d3d6798d9b382de4f7806cfe7b6a54`). Its allowlisted fields confirm `manual_listener_registered=true`, empty listener error, `manual_event_count=1`, dialog `Join this room?`, staged invitation count `0→1`, and room count `0→0`.
- The observer helper is `/media/4TBA/boru-build/brt057_native_run15.py` (SHA-256 `9098b302e8248064b9c52b462e2ba18283d31653f36ed8ec153ca2b160677554`). It subscribes to `boru://invitation-staged`, queries `list_staged_room_invitations` and `list_rooms` before and after dispatch, and writes sanitized counts plus a short room fingerprint.
- The dispatch helper `/media/4TBA/boru-build/brt057_native_event_run15.py` (SHA-256 `30657ecf33c96d54d75bf96ce59a8ade6f5c9d3e8397c3f4f8dadb927260aae7`) verified the isolated `xdg-mime` association was `boru-run15.desktop`, then called `xdg-open` using the protected `fixtures/valid.uri` file. Run15's private `mimeapps.list` selects that handler; no invitation payload is included here.
- Independent count-only rescan after the event covered `logs/driver.log` (84,588 bytes), `logs/xvfb.log` (0 bytes), and `home/.local/share/boru-chat/gossip-debug.log` (3,096 bytes): 3 files / 87,684 bytes, 0 invitation-ticket marker matches, 0 secret-assignment marker matches. No log lines or payloads were emitted.
- This verifies one warm-URI native event and a before/after staged/room-state observation. It does not pass the remaining cold-start, file/drop, adversarial, decision-side-effect, complete log-coverage, or CLI round-trip gates; overall disposition remains **BLOCKED / NOT ACCEPTED**.

## Fresh isolated run17 warm URI (2026-12-08)

- Exact current task snapshot artifact was rebuilt; SHA-256 `21a5d1b029a08f7e583d0aa8e20bd20083384761c4bba83d843af14eaea9d926`. Fresh disposable profile/runtime `/media/4TBA/boru-build/brt057-run17`, display `:94`, task observer reported PID `67362`, visible `Boru` window, recipient public file mode 0600. Selected-public-key fixture writer passed 1/1 and created 11 protected fixtures.
- `brt057_native_event_run16.py` dispatched one warm URI through `boru-run16.desktop`; `xdg-open` exit 0. Protected observer SHA-256 `d75e7f0d9bdb10d2332453701076f5165fd00627d32773d959a9d1a14358c97c`; event=1, dialog `Join this room?`, staged 0→1, rooms 0→0. Post-event count-only audit covered 3 files / 16,362 bytes, 0 ticket markers and 0 secret-assignment markers.
- This adds a second warm-URI evidence slice only. Cold URI, file open/drop, adversarial native cases, decision side effects, complete log audit and CLI round trips remain BLOCKED / NOT RUN; overall BRT-057 remains **BLOCKED / NOT ACCEPTED**.
- Separate fresh-process cold-start attempt used the same run17 disposable profile and protected valid URI, through its isolated OS URI handler on Xvfb `:95`. `xdg-open` timed out at 15s, although the exact app process and visible `Boru` window appeared; no confirmation dialog was observed. Read-only counts remained room_memberships 0→0, groups 0→0, authorization state 0→0. This demonstrates app startup but **does not prove URI delivery/staging**; cold delivery remains indeterminate and BLOCKED. Post-probe log scan: 5 files / 16,362 bytes, zero invitation-ticket and secret-assignment markers.
- Added a bundle association for `.boru-invite` (`application/x-boru-invite`, rank Owner) in `desktop/src-tauri/tauri.conf.json` and rebuilt the exact task snapshot successfully. In isolated run17, a test-only MIME association pointed `application/x-boru-invite` to the artifact; `xdg-open` on the protected `valid.boru-invite` exited 0. Read-back observer recorded one staged event/dialog, staged count 0→1, rooms 0→0. This is one OS file-open pass; a packaged DEB install and window drop remain unverified.

## Acceptance continuation update (2026-12-08)

- **Cold URI:** On run20, cold `xdg-open` timed out at 15s but launched the exact task artifact and displayed the profile chooser. It did not auto-select an identity. After a separate explicit user-equivalent profile selection, the visible confirmation screenshot showed the invitation prompt. Room membership/group/authorization counts remained 0→0; no join occurred.
- **Warm URI and cancellation:** On run23, one native valid URI yielded one staged event and one confirmation dialog (0→1, rooms 0→0). Selenium explicitly clicked `Cancel`; read-back showed dialog closed, staged 1→0, rooms 0→0, membership/group/authorization counts 0→0, and selected endpoint unchanged.
- **Files:** Run24 OS-opened 10 `.boru-invite` files (valid, managed1, boru1, unsigned, wrong recipient, malformed, invalid UTF-8, oversized, duplicate/multiline, symlink); all launcher exits were 0 and the aggregate observer saw only the first valid file stage, with no additional event from the nine invalid files. Run25 delivered a valid protected file by real GTK/X11 URI-list drag/drop to the Tauri window; exactly one native event/dialog was observed, staged 0→1, rooms 0→0.
- **Logs:** Runs20, 23, 24, 25 had complete discovered log-tree inventories and count-only marker scans with zero URI/ticket/secret-assignment matches. The scan does not prove absence from every semantic logging surface.
- **CLI:** Exact Iced CLI compiled from the isolated DEBSRV source snapshot; root, `open`, and `join` help invocations exited 0. No actual CLI ticket exchange or room join round-trip has been completed.
- **Run27 decision action:** On fresh isolated display `:109`, a verified native URI produced one event/dialog (staged 0→1, rooms 0→0). Selenium explicitly clicked `Accept invitation`; dialog closed, staged count 1→0, selected identity stayed unchanged, and authorization-state rows increased 0→1 while room-membership/group/visible-room counts stayed 0. This verifies explicit acceptance and signed authorization persistence but not a successful live join (fixture ticket had no peer endpoints).
- **Run-log audit:** Exact protected-source scan across run17/18/19/20/21/22/23/24/25/27 log trees found zero marker and zero exact-ticket/key-source matches; file counts and byte totals are detailed in `docs/brt-057-acceptance.md`.
- **Outstanding:** Native replay/deduplication with per-input read-back; successful membership transition after Accept; native Reject distinct from Cancel; installed DEB association; actual Iced CLI `open`→ticket→`join` round-trip. Thus **BLOCKED / NOT ACCEPTED**; no acceptance claim.

