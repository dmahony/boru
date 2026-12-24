# BRT-057 native ingress end-of-batch test script

**Safety / scope:** Run only on an explicitly disposable DEBSRV display and data tree, never VM-A/VM-B or a shared/user profile. Do not paste ticket URI/file contents, private keys, message content, or complete peer identities into a shell history, terminal transcript, screenshots, logs, attachments, or acceptance notes. Keep fixture/URI/file payloads in mode-0600 files and derive public identifiers only inside a helper that emits a short fingerprint. Use an isolated test topic and empty discovery secret. Do not proceed with native delivery unless the target app, display, selected disposable identity, data/log paths, and artifact hash are independently confirmed. Do not terminate or restart a process unless it is positively identified as belonging to this isolated run.

## 0. Preflight and evidence

1. Record branch/HEAD and full `git status`; confirm the workspace is the persistent acceptance worktree. Check for other writers before editing.
2. On DEBSRV, record process identity, display, visible Boru window, isolated XDG paths and permissions, artifact SHA-256, and sanitized log inventory. Never copy raw app logs; use an allowlisted marker/count scan only.
3. Confirm a selected disposable identity exists under the isolated profile. If not, create/select it through normal onboarding. Keep `secret_key.txt` mode 0600. Do not use the existing run7 data tree unless its ownership, isolation, permissions, and identity are positively established.
4. Build the signed recipient-bound v2 fixture using the project's existing signing helper semantics: owner-signed authorization event/bootstrap, test-only topic, empty discovery secret, and recipient matching the selected identity. Write payloads securely; do not print them. Verify fixture decode/recipient/signature through the project test helper, not by displaying bytes.
5. Save a sanitized before-snapshot: event/staged-invitation count, selected identity short fingerprint, active/joined-room count, and relevant membership count. No raw ticket or identity.

## 1. Native URI delivery

For each case, capture event count and safe staged metadata before/after, and whether a confirmation UI appeared. Do not count launcher return status alone as delivery evidence.

- Cold valid URI: close only the known isolated app cleanly, launch it with the isolated environment, deliver the URI through the registered native URI handler using a protected helper reading the payload file, and verify exactly one staged invitation and confirmation UI.
- Warm valid URI: with the same isolated app running, deliver the same fixture again through the OS URI handler. Verify one new event/action (not duplicate handling), expected staged state, and no room join before confirmation.
- Malformed inputs: malformed scheme/payload, invalid percent encoding, duplicate ticket parameter, unknown parameter, fragment, oversized payload, and ambiguous query. Deliver each through the same OS handler and separately record whether the OS delivered an event, the app rejected it, and event/state delta. Never infer rejection from a timed-out launcher.
- Legacy/unsigned and wrong-recipient signed fixtures: pass through native URI handling; verify safe rejection and zero staged/join side effects.

## 2. Native invite-file delivery

For a valid fixture, write a `.boru-invite` file mode 0600 in the isolated directory. Exercise (a) OS file-open association and (b) drop onto the Boru window separately. Confirm one event, safe staged metadata, and confirmation UI. Repeat one case to test duplicate behavior. Also test malformed/legacy/unsigned/wrong-recipient file payloads and wrong extension. Record event counts and safe before/after state separately for every case.

## 3. Confirmation and side effects

Using separate fresh staged valid invitations:

- Confirm: record click/action count, then verify exactly one join/room membership transition and expected target room state.
- Cancel/dismiss (the negative no-side-effect action): verify zero join/member change and state matches documented retry/cancel semantics. A separate Reject control is not required by the settled acceptance contract.

Compare snapshots before and after; do not rely on UI appearance alone. Audit logs after each phase using sanitized marker counts only.

## 4. Required result record

For every case, record exact command/helper name (without payload), exit status, native event count, state delta, and evidence reference. Distinguish OS event evidence from parser/unit test evidence. Mark an unrun or indeterminate case **BLOCKED**, not pass/fail. Keep the overall ledger **BLOCKED / NOT ACCEPTED** unless every mandatory row has direct native evidence and all security/side-effect checks pass. Run `git diff --check` after ledger updates; preserve prior ledger sections and all unrelated changes.

## 5. Current continuation status (2026-12-07)

- Run10 (`/media/4TBA/boru-build/brt057-run10`, display `:87`) remains preserved and must not be restarted or injected into. The completed isolated runs15/16 are evidence sources only; their processes were stopped. Use a fresh unique run root/display for any remaining test, and independently recheck process ownership, profile, artifact, and protected-file modes before delivery.
- A selected-recipient fixture writer and safe event/state observer are now available. Run16's writer passed with 11 protected fixtures; run15 recorded a valid warm URI native event and read-back staged/room state. See `docs/brt-057-acceptance.md` and `docs/brt-057-native-summary.md` for exact evidence and bounded log audit.
- Verified on fresh run17/run20: a valid cold-start URI presents the app's explicit profile chooser first, does not auto-select identity, and displays the invitation confirmation after a deliberate user profile selection. The launcher timed out but the app and rendered confirmation became visible; no membership/authorization changes occurred before user action.
- Verified on run23: one warm valid URI produced one staged event/dialog, and explicitly canceling it closed the dialog, removed the staged token, preserved the selected endpoint, and left room/membership tables unchanged. On run24, 10 `.boru-invite` open cases (valid, managed1, boru1, unsigned, wrong-recipient, malformed, invalid UTF-8, oversized, duplicate/multiline, symlink) produced exactly one staged action from the valid file and no additional action from the other nine in aggregate. On run25, an actual GTK/X11 URI-list drag-drop of the valid file produced one event/dialog, staged 0→1, rooms 0→0.
- Still **BLOCKED / NOT RUN**: repeated native link/file replay with per-input state snapshots and an actual CLI `open`→ticket→`join` round trip. Explicit Accept in run27 only persisted an authorization row because that fixture had no live peer; it does not establish successful membership. The captured run logs and exact protected invitation/key sources were audited in isolated runs with zero matches; this does not cover logs outside those run roots. URI/file negative-case state read-back is aggregate, not per-case. Overall remains **BLOCKED / NOT ACCEPTED** until all mandatory criteria have direct evidence. A distinct Reject control and installed-DEB execution are not required acceptance gates; Cancel/dismiss is the settled negative no-side-effect action.

## 6. Verified warm URI evidence (2026-12-07)

- Run15 used the current task-snapshot artifact, isolated root `/media/4TBA/boru-build/brt057-run15`, display `:92`, and exact app PID 4039460. The associated `boru-run15.desktop` handler was selected and `xdg-open` exited 0.
- The independent observer reported a registered listener with no error, one native event, one `Join this room?` dialog, staged invitations 0→1, and rooms 0→0. No confirm/reject/cancel action was issued.
- The event-time count-only log scan covered 3 files / 87,684 bytes and found zero invitation-ticket and zero secret-assignment marker matches. No raw logs or payloads were emitted.
- Run16 separately verified the selected-public-key fixture writer: 1 passed, 0 failed, 3,059 filtered; 11 protected fixture files. This is fixture-generator evidence, not completion of the remaining runtime matrix.

## 7. Fresh isolated run17 evidence (2026-12-08)

- Built the current task snapshot (artifact SHA-256 `21a5d1b029a08f7e583d0aa8e20bd20083384761c4bba83d843af14eaea9d926`) and used previously unused isolated root `/media/4TBA/boru-build/brt057-run17`, display `:94`, private XDG paths, and a fresh disposable profile. The selected-public-key fixture writer passed and generated 11 mode-0600 fixtures without printing their content.
- One warm valid URI was dispatched by the existing native event helper; isolated URI association `boru-run16.desktop`; `xdg-open` exit 0. Observer result SHA-256 `d75e7f0d9bdb10d2332453701076f5165fd00627d32773d959a9d1a14358c97c`: listener registered, one event, one `Join this room?` dialog, staged count 0→1 and rooms 0→0. Count-only log scan after delivery: 3 files / 16,362 bytes, 0 ticket marker matches, 0 secret-assignment marker matches.
- This is warm URI evidence only. Cold startup, `.boru-invite` open/drop, adversarial/replay cases, confirm/reject/cancel state effects, complete log audit, and real CLI round trips remain BLOCKED / NOT RUN. Preserve the overall disposition **BLOCKED / NOT ACCEPTED** until all criteria have direct evidence.
- The cold-start probe on Xvfb `:95` invoked the isolated URI handler with the protected valid fixture. `xdg-open` timed out at 15s; an exact artifact process and visible `Boru` window appeared, but no confirmation dialog did. Read-only SQLite counts for memberships, groups, and authorization state remained 0→0. Cold delivery/staging therefore remains indeterminate, not PASS.
- Added bundle-level `.boru-invite` association (`application/x-boru-invite`, Owner) in `tauri.conf.json`; the task snapshot rebuilt successfully. For the isolated run17 environment, a protected MIME/desktop association targeted the app. `xdg-open` on the protected valid `.boru-invite` file exited 0; observer read-back confirmed one staged event/dialog, staged 0→1 and rooms 0→0. This verifies OS file-open only; window-drop, packaged DEB registration, and file adversarial cases remain unverified.
