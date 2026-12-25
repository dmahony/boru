# React/Tauri authenticated diagnostics test contract

## Decision

Use a **test-only Tauri IPC command set**, not a network MCP server. The React/Tauri application already has a single native `DesktopRuntime`; an extra MCP transport duplicates lifecycle and protocol wiring without adding value to desktop automation. This is separate from (and does not change) the legacy Iced-binary CLI MCP service or its agent-test contracts.

## Build and exposure boundary

The Tauri crate's `diagnostics-test` Cargo feature is opt-in and disabled by default. Test-only commands and their module are compiled and registered only under `cfg(all(feature = "diagnostics-test", debug_assertions))`. Never enable this feature for release, packaging, signing, or distribution builds. The ordinary React invoke API and its production command allowlist remain unchanged. The `test_diagnostics_ping` command is a gated skeleton to establish the seam; it is not yet a complete GUI automation API.

## Authentication and locality

Tauri IPC is the transport; there is no TCP listener, HTTP endpoint, or Unix socket. The privileged webview origin is the local Tauri application. Every test command must additionally require the test harness's `BORU_TEST_DIAGNOSTICS_TOKEN` and reject missing/empty/mismatched credentials. The harness must inject a fresh, high-entropy token only into the test process and pass it in each command request; do not persist it, log it, expose it to production React code, or accept it from a remote client. Token comparison should avoid content-dependent early exit (the skeleton uses a constant-time byte fold after length validation).

Enabling the feature is itself a test-build trust decision; authentication is defense in depth, not a claim that a feature-enabled binary is safe to distribute. Do not enable remote Tauri origins or add a listening socket as part of this contract.

## Allowed actions and mapping

Expose only explicit, typed operations needed by desktop tests. Prefer read-only probes first:

| Test action | Existing Tauri/runtime path |
| --- | --- |
| `ping` / readiness | `AppState.runtime` presence; gated `test_diagnostics_ping` skeleton |
| snapshot and event cursor | existing `get_app_snapshot` / `DesktopRuntime::get_app_snapshot_with_revision` |
| room/contact/network/settings inspection | existing read commands (`list_rooms`, `get_contacts`, `get_network_status`, `get_settings`) |
| send a fixture message or open a room | delegate to existing `send_message` / `commands::open_room::open_room`, with test-owned fixture data |
| await visible state | `DesktopRuntime` sequenced UI events / existing replay cursor contract, with bounded timeout |

The test interface must not expose arbitrary filesystem paths, shell execution, raw database access, key material, arbitrary runtime mutation, or a generic command dispatcher. Mutating actions should be added only as narrowly scoped wrappers around existing production commands, not by expanding those commands' semantics. Keep test credentials out of command logs and error details.

## One-shot signed updater staging handoff

The Windows updater fixture may opt into one staging pass only in a debug build
with `diagnostics-test` enabled. The test runner must start the normal stable
launcher; it must not start an unmanaged Tauri child or invoke the staging
helper directly. The launcher forwards the trigger to the first supervised
child, removes it from its own environment after that spawn, and reopens the
activation journal after that child exits successfully. Candidate, known-good,
and rollback launches therefore do not stage again.

The test runner supplies these process environment values to the outer
launcher:

| Variable | Required value |
| --- | --- |
| `BORU_DIAGNOSTICS_UPDATE_STAGE_ONCE` | Exactly `once`; consumed by the first supervised child only. |
| `BORU_DIAGNOSTICS_UPDATE_PUBLIC_KEY` | The fixture's test-only public signing key. Keep its private key in memory in the fixture task; never persist or log it. |
| `BORU_DIAGNOSTICS_UPDATE_ENDPOINT` | An HTTP URL with an explicit port and a loopback IP literal (`127.0.0.1` or `[::1]`); credentials, hostnames, query strings, fragments, and non-loopback hosts are rejected. |
| `BORU_DIAGNOSTICS_UPDATE_DATA_DIR` | An explicit absolute disposable directory owned by the fixture run. Do not use or fall back to a user's Boru profile. |

The same data directory is used for the launcher's activation journal, the
supervised child's setup, and the staged candidate. Missing or invalid fixture
inputs fail closed. The test child uses Tauri's `UpdaterExt::updater_builder`,
the fixture key/endpoint, `check`, `StagedUpdate::download`, and
`stage_signed_update`; it does not call `Update::install` or bypass signature
verification. A successful early child exit means only that the activation
intent was staged. It is not evidence that the candidate passed native health
or rollback acceptance; the downstream fixture and native acceptance tasks
must verify those outcomes independently.

The fixture task should generate a fresh ephemeral signing key and signed ZIP
in memory, bind its server only to loopback, and launch the installed
`boru-desktop` stable launcher with these values using a child-process API
(not a shell command containing key material). The signed ZIP must match the
Windows updater layout expected by the launcher. Preserve the complete stdout,
stderr, process exit, activation-journal, and candidate-health observations in
the fixture's private run directory, but redact public-key and endpoint details
from shared task output and never record the private key.

## Future contract requirements

Before adding more actions, define stable request/response DTOs, timeouts, cleanup behavior, and tests for missing/wrong tokens and feature-off absence. Test builds should prove production IPC remains exactly the same when the feature is off. Any operation that starts state must have a corresponding cleanup operation. The CLI MCP and its existing tests remain independently maintained.
