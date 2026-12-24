# Friend lifecycle two-peer fixture

`scripts/e2e/friend_lifecycle_two_peer.sh` launches two independent Boru Tauri
instances (`alice` and `bob`) with separate, private XDG data/config roots. It
never opens the user's default profile. Each run gets a random temporary root;
Ctrl-C or termination stops both process groups and removes that root. Set
`ARTIFACT_DIR` to preserve per-peer stdout logs and profile databases after
shutdown (these contain generated test identities; treat them as sensitive).

Prerequisites: a built `boru-desktop` binary, Bash, Python 3, and either an
active graphical session or `xvfb-run`. Example:

```sh
cargo build --manifest-path desktop/src-tauri/Cargo.toml --bin boru-desktop
ARTIFACT_DIR=/tmp/friend-run-evidence \
  scripts/e2e/friend_lifecycle_two_peer.sh
```

Override `TAURI_BIN` for an alternate binary and `STARTUP_TIMEOUT` (positive
integer, default 60) to bound profile initialization. Once both SQLite profiles
exist, the launcher emits a JSON descriptor to stdout and keeps both apps alive
for a UI/IPC driver. The driver must attach to both real desktop windows and use
the production UI/IPC controls; fixture seeding or mock IPC is not lifecycle
evidence. This launcher alone does not assert peer discovery, friend events, or
lifecycle success. Pair it with the friend-lifecycle driver after that driver's
production selectors and actions are available; record each action/result and
captured UI/store evidence separately. Room-chat/BRT-028 tests are not a
substitute.
