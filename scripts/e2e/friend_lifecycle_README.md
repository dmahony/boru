# Friend-lifecycle two-peer E2E runner (integration-gated)

`friend_lifecycle_driver.py` is a separate, friend-specific runner. It does not
reuse BRT-028's room suite and never seeds conversations or relationship rows.
It targets the real People / request / accept / decline / block / message and
profile-edit controls, the separate Boru peer MCP endpoint, and the supported
`get_app_snapshot` read. Missing UI controls fail closed. The JavaScript-origin
request attempt must be explicitly rejected. All lifecycle observations must
come from the live UI or peer; no mocked invoke or fabricated acknowledgements
are accepted.

Do not run the live workflow until the friend UI/IPC integration and the
`t_7a94a691` run gate are complete. The driver additionally requires the
explicit `BORU_FRIEND_E2E_ENABLED=1` opt-in. The current implementation is a
runner contract targeting the integration's control surface; MCP friend method
names and UI selectors must match the completed integration before enabling it.

The launcher `friend_lifecycle_two_peer.sh` creates a unique mode-0700 temporary
root containing independent Tauri XDG data/config/runtime and peer data roots,
selects isolated localhost ports, checks occupancy before startup, waits for
real DB/MCP readiness, and uses dedicated process groups with bounded TERM/KILL
cleanup. It never uses process-name kills or relationship/database fixtures.

Focused contract tests (safe; no Boru processes started):

```sh
python3 -m unittest scripts/e2e/test_friend_lifecycle_driver.py -v
bash -n scripts/e2e/friend_lifecycle_two_peer.sh
```

The runner must be reviewed against the integrated UI and MCP method contract
before it is enabled for live evidence. It is not evidence of friend acceptance
or delivery until the separate live run has passed.
