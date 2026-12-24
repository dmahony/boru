# Peer workflow coverage boundaries

This is an explicit coverage inventory; a protocol-level test is not evidence that a frontend or full workflow was exercised.

| Workflow/lane | Evidence available here | Boundary / unsupported fixture |
|---|---|---|
| Three-peer room join and gossip fan-out | `test_three_peer_mesh::interop_three_peers_message_flow` joins A/B/C on one topic and verifies each recipient receives messages from the other two. | This test is in-process and does not reopen a per-peer database; it is not three-process durable-state coverage. |
| Two-process signed text and read acknowledgement | `test_peer_chat_e2e::bidirectional_signed_messages_receipt_and_sqlite_persistence` uses separate OS processes, endpoint identities and SQLite files; checks received content, exact signed receipt, deduplication and reopened rows. | Two peers only; it does not prove three-peer receipt fan-out or a DM-specific transport. |
| Mixed Tauri/Iced peer | Not covered. | The process harness starts the `child_peer_process` integration-test function; there is no Tauri/Iced frontend executable or frontend adapter fixture in that test. The Iced UI integration tests do not expose a process-level peer endpoint that the test harness can drive, and the Tauri desktop command surface is not compiled into this `net,test-utils` test target. |
| File transfer | Existing protocol-specific transfer tests cover their own APIs. | `test_peer_chat_e2e` has no blob store, transfer protocol handler, file fixture negotiation, or transfer persistence assertion; signed gossip text is not a file transfer. |
| Offline relay delivery | Not covered by the process test. | Its relay fixture (`iroh::test_utils::run_relay_server`) is online and all peers are running concurrently; there is no stopped-recipient mailbox/outbox fixture or restart/reconnect phase in `test_peer_chat_e2e`. |
| Companion client compatibility | `companion_protocol_compat` passes its four protocol-fixture tests with `--no-default-features --features protocol-only`, including v1 wire-shape round trips and rejection of unsupported major versions. | No companion executable is spawned as a peer by `test_peer_chat_e2e`; `companion_probe` is an example binary, not a Tauri/Iced peer fixture. Protocol fixture compatibility is not mixed-version peer interoperability. |
| Secure tunnel | Separate tunnel tests cover tunnel APIs. | `test_peer_chat_e2e` starts only the `GOSSIP_ALPN` router and has no tunnel ALPN/service or tunnel stream fixture. |

No networking, cryptography, identity, persistence schema, or frontend production code is changed by this inventory. Do not interpret separate unit/integration tests as end-to-end mixed-frontend workflow coverage.
