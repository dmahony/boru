# Tauri peer acceptance coverage status

The current Tauri command fixture (`src/test_fixture.rs` plus `src/tests/common`) starts a `DesktopRuntime` in-process against a temporary directory and can restart that runtime. It is not a process harness: it does not build/launch the desktop executable or communicate with a running app process. The repository's shared `tests/support` helpers create in-process Iroh peers and likewise do not launch Tauri processes. Therefore independently launched Tauri-peer acceptance coverage cannot be truthfully implemented using the existing shared harness.

## Direct-message delivery — unsupported by the Tauri command surface

`src/lib.rs` registers `send_message`, which takes a `conversation_id` and calls `runtime.room_sender_session().broadcast(...)`; this is group-room gossip. It does not provide a direct-message send command or establish a recipient-specific DM session. The Tauri runtime does expose inbox event handles internally, but `invoke_handler!` registers no command to send a DM through that protocol. The existing IPC `send_message` test proves the local room broadcast and its sender-side durable row, not receipt by a second peer. Thus there is no supported command/API to trigger the requested peer-to-peer DM scenario or a recipient delivery/protocol acknowledgement from the app process.

## File transfer — unsupported by the Tauri command surface

The registered `media_begin_upload`, `media_write_chunk`, `media_finish_upload`, `media_read_chunk`, and `media_cancel` commands are owner-scoped IPC media-handle operations in `media_handles`; they only stage/read bytes for IPC and do not send a file to a peer. The Tauri `invoke_handler!` has no file-offer/send or recipient-accept/download command. Consequently no real peer transfer can be initiated through the Tauri app API, and no receiving-peer transfer acknowledgement or persisted received-file state can be observed through a Tauri process.

## Existing narrower checks

The Tauri command test `send_message_returns_receipt_and_replay_conflicts_without_second_send` verifies the local `send_message` command produces one room gossip broadcast and the matching sender-side persisted message. `harness_invokes_commands_after_runtime_restart` verifies that fixture state can be reopened after runtime restart. Neither is peer delivery coverage and neither is represented as such. Do not seed a recipient row or use UI events as a substitute for transport receipt.

To enable the requested acceptance cases, the app needs explicit Tauri API/fixture support for (1) recipient-targeted DM send through the existing DM/inbox protocol and a recipient-side persisted receipt/ack observer, and (2) real file-offer/send plus receive/accept/download and a durable received-file observer. A process-level test harness must then launch two desktop instances with separately provisioned profile directories and control those APIs. No production networking, crypto, identity, or stored-user-data behavior was changed here.
