# Two-peer messaging and persistence smoke

Run this on two GUI-capable peers against disposable profiles and data directories. Never use real user data. Build both peers from the exact revision being tested; record OS, revision, time and redacted peer identifiers.

1. Start peer A and peer B in the same room/conversation and wait for readiness.
2. Send a unique marker from A to B. Verify B displays it exactly once with the correct sender, and A reaches the delivery acknowledgement state supported by this build. Record the literal UI state.
3. Send a different marker from B to A; verify the same conditions in reverse. Both directions are required.
4. Close both clients cleanly and restart against the same disposable data directories. Reopen the conversation; verify messages remain and are not duplicated.
5. Confirm the disposable SQLite store reopens successfully and its schema/user_version remains valid, using existing store APIs or read-only inspection.
6. Save redacted logs/screenshots and record pass/fail. Missing, duplicated, unacknowledged or non-persistent messages fail. Separate transport/peer lifecycle issues from persistence failures.

Do not infer success from diagnostic probes or automated unit tests. This live GUI smoke was not run for the baseline because no GUI peer host was available on DEBSRV. This procedure covers received-message persistence; it does not establish offline queue or lost-ACK recovery.
