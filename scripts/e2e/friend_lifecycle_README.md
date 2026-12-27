# React/Tauri two-peer friend-lifecycle fixture

`scripts/e2e/friend_lifecycle_driver.py` is an opt-in Linux WebDriver runner that launches two independent Tauri/WebView processes with distinct, disposable XDG roots and normal first-run-created identities. Its UI flow submits and declines an invitation, submits and accepts a reverse invitation, verifies the relationship in the other WebView, edits the display name through My profile, starts a DM through the accepted-friend UI, sends a unique message and requires that message to render in the other peer, blocks the relationship, and makes a direct JavaScript-originated Tauri command attempt that must fail with `BLOCKED_PEER`. It then closes and relaunches peer A against the same disposable roots and checks profile display name and DM history survive restart.

The runner does not seed SQLite, use Boru MCP/Iced GUI actions, or mock IPC. The JS bypass step invokes the registered Tauri command from WebView JavaScript after the UI block; the assertion is the typed backend rejection. A remote DM receipt is only recorded after the exact unique body appears in peer B's message view.

## Safety and provenance gates

The runner refuses to start unless all of these hold:

- `BORU_FRIEND_E2E_ENABLED=1` is set.
- The task worktree is clean, and its `git rev-parse HEAD` equals the exact DEBSRV `git rev-parse HEAD` supplied in `--remote-source-sha`.
- The local `--boru-bin` SHA-256 equals the DEBSRV binary SHA-256 supplied in `--remote-binary-sha256`.
- `/proc` and `ss` are available; the runner obtains two ephemeral loopback WebDriver ports and verifies each listener belongs to its own process group before attaching.
- `tauri-driver`, `WebKitWebDriver`, Selenium, and an X display are available. Run under `xvfb-run -a` on the isolated build host.
- The artifact directory and `TMPDIR` are outside the repository.

Each listener PID is checked against the process group started by this run. Selenium's HTTP request timeout is capped at 10 seconds so `quit()` cannot indefinitely block owned-process cleanup. The runner terminates only owned process groups, verifies each dynamically allocated port is free afterward, and removes the private runtime root only after cleanup succeeds. On onboarding timeout it retains a screenshot of the disposable first-run screen and driver logs in the private evidence directory. Evidence omits peer IDs, profile names, and invitation contents. If cleanup fails, the result is failed and the private runtime root is retained for manual cleanup. A driver/test-contract pass is not a live E2E result.

## Build and invocation

Run `/home/dan/bin/rb` from this exact task worktree to verify Rust sources. The live WebKit runner must receive the Tauri CLI-built executable: a plain Cargo binary can attempt to load the development URL instead of the embedded frontend custom protocol. On DEBSRV, run the following from this exact source tree and capture the resulting source SHA and executable hash before launch:

```sh
/home/dan/bin/rb check --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop
cd desktop
pnpm exec tauri build --debug --no-bundle
cd ..
```

Pass the debug executable produced under `desktop/src-tauri/target/debug/boru-desktop` (confirm its actual path exists) and its exact `sha256sum` output to the runner. Do not use a plain `cargo build` artifact for the live WebKit run.

```sh
xvfb-run -a env BORU_FRIEND_E2E_ENABLED=1 TMPDIR=/path/outside/the/repository python3 scripts/e2e/friend_lifecycle_driver.py \
  --boru-bin /path/to/verified/boru-desktop \
  --remote-source-sha <exact-debsrv-git-rev-parse-head> \
  --remote-binary-sha256 <exact-debsrv-sha256sum> \
  --artifacts-dir /path/outside/the/repository/friend-react-e2e \
  --run-timeout 600
```

`--run-timeout` is bounded from 60 to 900 seconds. The runner never derives or guesses the remote revision/hash. It creates new identities only through React onboarding and writes private per-run `result.json` evidence outside the repository.

## Safe checks (no app or profile launch)

```sh
python3 -m unittest discover -s scripts/e2e -p 'test_friend_lifecycle_driver.py' -v
python3 -m py_compile scripts/e2e/friend_lifecycle_driver.py scripts/e2e/test_friend_lifecycle_driver.py
python3 scripts/e2e/friend_lifecycle_driver.py --help
git diff --check
```

These checks validate source contracts and syntax only. They do not establish live UI, transport, persistence, or cleanup acceptance. Final remote DEBSRV suite acceptance remains owned by task `t_3b43a9f9`.

## Local implementation verification record

Implementation was based on integrated source commit `19f3bf114e84f02b30c0288b3df18134b8d0623c`; the task-owned changes are committed as `7cb8bf32ffe93de4200fa496e0909e3420f9bb59` (three files; `git diff HEAD^ HEAD --check` passed). The focused local commands and outcomes were:

```text
python3 -m unittest discover -s scripts/e2e -p 'test_friend_lifecycle_driver.py' -v
  PASS: 7 tests
python3 -m py_compile scripts/e2e/friend_lifecycle_driver.py scripts/e2e/test_friend_lifecycle_driver.py
  PASS
python3 scripts/e2e/friend_lifecycle_driver.py --help
  PASS
(cd desktop && pnpm test)
  PASS: 13 files, 48 tests (component/invoke-mock coverage is not live E2E)
(cd desktop && pnpm typecheck)
  PASS
(cd desktop && pnpm build)
  PASS: 124 Vite modules
(cd desktop/src-tauri && cargo test --lib friend_)
  PASS: 4 passed, 43 filtered (Tauri command test harness, not two-process E2E)
git diff HEAD^ HEAD --check
  PASS
```

The independent-process live runner was NOT RUN: this environment has no `tauri-driver` or `WebKitWebDriver` on PATH, Python `selenium` is not installed, and `DISPLAY` is unset (although `xvfb-run` exists). No live two-peer delivery, typed bypass, restart persistence, cleanup, binary hash, or DEBSRV acceptance is claimed here. Those require the runner-capable DEBSRV execution/gate owned by `t_3b43a9f9`.
