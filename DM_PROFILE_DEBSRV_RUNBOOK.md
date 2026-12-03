# DEBSRV DM/profile persistence verification runbook

## Source inspected

Use the integrated verification checkout at commit `d809d6de483ec142f39e9f0709ff2d50aa9387d4` (it contains authorized desktop profile/DM commands commit `21fd7b7b41f50f44f2bb475e4dad34378692966f`). Do not alter or delete the user's data directory or identity keys.

## Automated checks (from the repository root)

```sh
rb test --lib local_profile_text_authorization_and_reload
rb test --bin boru --features gui local_profile_store_hydrates_editable_text_from_sqlite
rb test --lib -- dm
rb test --test test_outgoing_dm_transaction
```

The first two test local profile authorization, SQLite persistence/reopen, and startup hydration. The latter two cover direct-message behavior and transaction/history ordering/restart at the storage level.

## Manual desktop exercise

1. Connect to DEBSRV with the operator's established desktop/MCP access and launch the same Boru desktop build/configuration normally used for verification. Preserve the existing data directory and identity.
2. Open **Friends**, select a peer whose relationship is **Friends**, open their profile, and use the direct-message action. Record the displayed thread/conversation identifier.
3. Send at least two uniquely identifiable messages (e.g. `restart-check-1` then `restart-check-2`). Record the visible order and read state if the UI exposes it.
4. Open **Settings → Profile**, change display name and bio, save, and record the resulting values. Profile updates from a peer are only accepted when the authorized friend relationship permits them; do not test by editing SQLite directly.
5. Close Boru cleanly. Restart it using the exact launch mechanism used in step 1 (desktop process/session manager); the task materials do not identify a DEBSRV systemd unit or canonical restart command, so do not guess one. Reopen the same profile and DM thread.
6. Verify the same thread ID, both messages in original order, applicable read state, and saved display name/bio. Record observations and logs; distinguish UI hydration failure from missing DB rows.

## Restart command discovery

Before restarting, establish the actual deployment/launch method on DEBSRV (for example, inspect the running process and its owning user/session or ask the operator). Stop and relaunch that exact executable/session without removing the data directory, SQLite database, configuration, or identity files. This runbook intentionally does not prescribe a `systemctl` unit because none is identified in the repository/task context.
