# Friend-lifecycle two-peer E2E runner

`friend_lifecycle_driver.py` runs a friend-request lifecycle against two fresh,
independently launched Boru GUI peers. It uses the app's gated GUI-test IPC to
queue real `GuiCommand` actions into each peer's normal Iced update loop, then
checks the application snapshots and persisted request statuses from both
instances. This is not mock-only IPC, direct SQLite seeding, or BRT-028 room
coverage. It verifies mutual discovery, one declined request (including its
remote delivery), then a new request accepted in the opposite direction
(including remote delivery).

## Prerequisites and invocation

Build the `boru` GUI binary from this exact checkout. On Linux, the runner also
requires `xvfb-run`, `ss`, `setsid`, `ps`, Bash, Python 3, and `/proc` access.
The fixture uses Xvfb internally, so it does not attach to an existing desktop
session. The launcher checks the needed commands and refuses to run without the
explicit opt-in.

```sh
cargo build --features gui --bin boru
BORU_FRIEND_E2E_ENABLED=1 \
  python3 scripts/e2e/friend_lifecycle_driver.py \
    --boru-bin target/debug/boru \
    --artifacts-dir /path/outside/the/repository/friend-lifecycle \
    --run-timeout 300
```

`--run-timeout` is bounded from 60 through 900 seconds. The default is 300.
The artifacts directory must be outside the repository; each run creates a
private run-specific evidence directory there. `TMPDIR` controls the disposable
runtime root and must also be outside the repository. Evidence includes redacted
lifecycle summaries, result metadata, and redacted logs; it omits peer/request
identifiers and private identity files. Treat evidence as operational data
nonetheless.

The launcher creates two private home/XDG/data/config/cache/state/runtime/tmp
roots, independently named peers, isolated UDP/TCP ports, and separate Xvfb
sessions. It verifies process-group/listener ownership and checks real MCP ping
readiness before exposing its descriptor. The driver checks unique peer
identities and discovery from both directions, drives request/decline and
request/accept through real GUI actions, reads both peers' live request status,
and enforces a total deadline. Owned process groups are stopped and the
runtime root removed on success and failure. No existing profiles are reused.

## Supported control anchors

- GUI action transport and snapshots: `src/bin/boru/mcp_server.rs`
  (`boru_send_gui_action`, `boru_gui_get_action_status`,
  `boru_get_gui_snapshot`). The driver uses the action queue, not a test-side
  mock or direct database mutation.
- Actual UI event path: `src/bin/boru/app.rs` and `src/bin/boru/app/contacts.rs`
  consume queued friend actions through the normal app update/navigation path.
- Signed lifecycle transport and application: `src/friend_request.rs`,
  `src/contact_control.rs`, and `src/bin/boru/app/chat.rs`.
- Test-only actions are gated by `--enable-gui-test-actions` and the loopback
  MCP server; the launcher passes that flag for both isolated peers.

## Safe contract checks

These checks do not launch Boru or create identities:

```sh
python3 -m unittest discover -s scripts/e2e \
  -p 'test_friend_lifecycle_driver.py' -v
python3 scripts/e2e/friend_lifecycle_driver.py --help
bash -n scripts/e2e/friend_lifecycle_two_peer.sh
git diff --check
```

Contract checks and launcher startup alone are not live acceptance. The
separate downstream lifecycle gate owns an authorized live run and must inspect
the resulting evidence before claiming two-peer acceptance.
