# React/Tauri two-peer invitation and acceptance fixture

`scripts/e2e/friend_lifecycle_driver.py` is an opt-in Linux WebDriver runner for the bounded invitation-and-acceptance slice. It opens two separate Tauri apps with independent WebDriver sessions and drives the shipped React controls: normal first-run identity creation, invitation generation on A, invitation submission on B, incoming-request refresh/accept on A, and a read-only profile refresh on B. It does not use Boru MCP, Iced GUI actions, direct SQLite seeding, or mocked IPC.

This is not full friend-lifecycle acceptance. Decline, blocking/bypass rejection, direct-message delivery, and profile persistence after close/reopen remain NOT VERIFIED. A passing runner result must not complete the task while the original acceptance rows remain open.

## Safety and provenance gates

The runner refuses to start unless all of these hold:

- `BORU_FRIEND_E2E_ENABLED=1` is set.
- The task worktree is clean, and its `git rev-parse HEAD` equals the exact DEBSRV `git rev-parse HEAD` supplied in `--remote-source-sha`.
- The local `--boru-bin` SHA-256 equals the DEBSRV binary SHA-256 supplied in `--remote-binary-sha256`.
- `/proc` and `ss` are available; loopback WebDriver ports 4444 and 4445 are free before either process starts.
- `tauri-driver`, `WebKitWebDriver`, Selenium, and an X display are available. Run under `xvfb-run -a` on the isolated build host.
- The artifact directory and `TMPDIR` are outside the repository.

The driver checks each listener PID against the process group it started, quits each WebDriver session, terminates only its owned groups, verifies both ports are free afterward, and removes the disposable profile roots only after cleanup succeeds. Evidence omits peer IDs and invitation contents. If cleanup fails, the result is failed and the private runtime root is retained for manual cleanup.

## Build and invocation

Run `/home/dan/bin/rb` from this exact task worktree for the required DEBSRV check/build. Before launching, record the exact remote source SHA and built-binary hash, then use those readbacks in the command:

```sh
/home/dan/bin/rb check --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop
/home/dan/bin/rb build --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop

xvfb-run -a env BORU_FRIEND_E2E_ENABLED=1 \
  TMPDIR=/path/outside/the/repository \
  python3 scripts/e2e/friend_lifecycle_driver.py \
    --boru-bin /path/to/verified/boru-desktop \
    --remote-source-sha <exact-debsrv-git-rev-parse-head> \
    --remote-binary-sha256 <exact-debsrv-sha256sum> \
    --artifacts-dir /path/outside/the/repository/friend-react-e2e \
    --run-timeout 300
```

`--run-timeout` is bounded from 60 to 900 seconds. The runner never derives or guesses the remote revision/hash. It creates fresh identities only through the normal React onboarding flow and writes evidence to a private, run-specific `result.json` outside the repository.

## Safe checks (no app or profile launch)

```sh
python3 -m unittest discover -s scripts/e2e -p 'test_friend_lifecycle_driver.py' -v
python3 -m py_compile scripts/e2e/friend_lifecycle_driver.py scripts/e2e/test_friend_lifecycle_driver.py
python3 scripts/e2e/friend_lifecycle_driver.py --help
git diff --check
```

These checks validate driver contracts and syntax only. They do not establish live UI, transport, persistence, or cleanup acceptance. A live result must be reconciled against every original acceptance row.
