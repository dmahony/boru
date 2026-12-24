# Desktop peer projection contract (Iced → Tauri/React)

**Scope:** adapter/projection only. This note specifies how the existing Rust networking and presence facts should be projected for React; it does not change P2P behavior.

## Existing source of truth and Iced mapping

| Meaning | Existing producer / source | Iced consumer / caveat |
|---|---|---|
| Discovered | `src/bin/boru/main.rs`: mDNS `DiscoveryEvent::Discovered`/`Expired`; `DiscoveryService::peer_updates()` maps `PeerUpdate::{Seen,Advertised,Expired}` to `DiscoveredPeersUpdate`. Discovery service types are in `src/discovery_service.rs`. | `src/bin/boru/app.rs`: `DiscoveredPeersUpdate`, `AppMessage::NewDiscoveredPeers`, subscription `DiscoveredPeersRxHandle`, `update_discover`, `discovered_peers` and `view_sidebar_discovered_peers`. This is a candidate/visible list, not proof of connection; DHT member discovery is not equivalent to mDNS address resolution. Expiry removes visible discovery, not identity/friend records. |
| Connecting | Core dial path in `src/discovery/connectivity.rs` applies `ConnectivityEvent::EndpointConnecting` before dial; reconnect orchestration in `src/control_plane/reconnect.rs`; UI room-open progress via `AppMessage::OpenRoom` / `RoomOpened` in `app.rs`. | `PeerConnectivityState::Connecting` maps to `PeerPresence::Connecting` through `peer_presence_from_connectivity` (app.rs). Room-level `room_loading`/`sender` and peer-level connection are distinct. |
| Connected | Gossip lifecycle: `Event::NeighborUp` in `src/discovery_service.rs` applies `EndpointConnected`; direct-topic join/reception applies `TopicJoined`/`DirectMessageReceived` in core paths. Iced room receiver produces `NetEvent::NeighborUp` (`src/chat_core/net_event.rs`). | Iced applies neighbor status and tracks `neighbors`; `RoomOpened` and `ConnCountsResult` update room/mesh health. Canonical core state is `PeerConnectivityState::{Reachable,DirectTopicReady}`; either is endpoint-online, only latter means direct messaging ready. |
| Disconnected / failed | Gossip `Event::NeighborDown` in `discovery_service.rs` applies `EndpointFailed` (usually `Degraded`, not immediately offline); `PeerUpdate::Expired` is discovery TTL expiry. Iced callback receives `NetEvent::NeighborDown` in `src/chat_core/net_event.rs`. | Iced neighbor removal and `peer_presence_map` removal occur on `on_neighbor_status_change` handling; `refresh_peer_presence` ages retained timestamps to `Away`. These are separate from connectivity store `Degraded` and `OfflineStale` semantics. Do not conflate room-scoped neighbor-down with globally offline. |
| Presence | Signed `Message::{Presence,PresenceWithTicket,Heartbeat}` dispatch in `src/chat_core/net_event.rs` invokes `ChatCallbacks::record_presence` / `record_activity`; Iced sends presence heartbeats in `app.rs` (`OpenRoom`, `ConnMonitorTick`). Friend ping independently emits `FriendEvent::StatusChanged` in `src/chat_core/friend_ping.rs`. | `app.rs`: `handle_friend_event` updates friend status and `peer_presence_map`; `peer_presence` is timestamp-based (`Online/Away/Offline`); optional `ui_presence` uses the connectivity state machine; `PeerPresence` also includes `RecentlySeen`, `Connecting`, `Unknown`. Friend status, gossip presence, room membership, and endpoint connectivity are separate observations. |

## Canonical Rust projection

Add a desktop-facing DTO layer in `src/snapshot.rs` (or a focused `src/desktop_runtime/peer_projection.rs` module re-exported there). Keep protocol/core state types internal and map them explicitly:

```rust
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PeerProjection {
    pub peer_id: String,                  // canonical PublicKey display; never alias as identity
    pub discovery: DiscoveryProjection,
    pub connection: ConnectionProjection,
    pub presence: PresenceProjection,
    pub updated_at_ms: i64,               // observation time, not identity metadata
}

enum DiscoveryProjection { Unknown, Discovered { sources: Vec<DiscoverySource> } }
enum DiscoverySource { Mdns, DiscoveryMesh, Ticket, KnownAddress }
enum ConnectionProjection { Unknown, Connecting, Connected, Degraded, Disconnected }
enum PresenceProjection { Unknown, Online, Away, Offline }
```

`DirectTopicReady` is an orthogonal readiness fact, not a synonym for transport connection; include `direct_topic_ready: bool` in the DTO (or separate readiness enum) if consumers need it. Prefer stable strings/serialized enums, no Rust debug formatting. `sources` means evidence/source only, not trust or permission. Presence projects authoritative core connectivity/expiry and friend/presence observations according to one Rust policy function; retain provenance if observations disagree rather than letting JS infer precedence. Existing Iced `PeerPresence` (`RecentlySeen`) is a UI label derived from discovery; React may render it as a label but must not treat it as authenticated presence.

## Transition contract

Use `PeerConnectivityStore::apply` and its `transition(state,event)` in `src/control_plane/connectivity.rs` as the only authority for connection transitions. It is a deterministic event transition function; an unsupported, duplicate, stale, or irrelevant event is a no-op (`None`), not a frontend error and never fabricated progress.

- `Unknown → Discovered → Connecting → Reachable → DirectTopicReady` is a common path; discovery may be skipped when an address is already known, and endpoint success can therefore go `Unknown → Reachable`.
- `Discovered/Connecting/Reachable/DirectTopicReady → Degraded` on `EndpointFailed` (except duplicates); `Reachable/DirectTopicReady → Degraded` on topic join failure.
- `Unknown/Discovered/Connecting/Reachable/Degraded/OfflineStale → DirectTopicReady` on actual `TopicJoined` or `DirectMessageReceived`; do not infer it from discovery, mDNS, relay/path type, or endpoint connection.
- `Discovered/Connecting/Reachable/DirectTopicReady/Degraded → OfflineStale` on TTL timeout; `OfflineStale → Discovered|Connecting|Reachable|DirectTopicReady` only on fresh evidence/events. `Degraded → Connecting|Reachable|DirectTopicReady` on retry/success.
- Idempotent repeats are no-ops. `Unknown + EndpointFailed/Timeout`, path changes, outbound send attempts, and inbound gossip diagnostics cannot create or advance connectivity. `Degraded + DiscoverySeen` is intentionally a no-op; fresh announcement alone does not clear failure.
- A discovery expiry removes active discovery evidence; it does not itself prove endpoint disconnection. Room `NeighborDown` is scope-limited evidence and must not overwrite friend presence globally without the Rust policy/store deciding it.

`FriendStatus::{Unknown,Online,Offline}` and timestamp-derived `Away` are independent presence observations. Only Rust owns TTL/precedence and authorization/reconnect policy. JS may sort/filter/render projections; it must not authorize peers, decide friend status, initiate reconnection policy, or mutate core connectivity.

## Tauri / React boundary

Existing bridge is in `desktop/src-tauri/src/lib.rs`: `get_app_snapshot`, `replay_ui_events`, `UI_EVENT = "boru://ui-event"`, and `boru://resnapshot-required`. Build peer projections into the Rust `AppSnapshot` (or a peer-list snapshot command); deliver typed peer upserts/removals through the existing sequenced `UiEvent` journal and envelope, not an unsequenced parallel event stream. React bootstrap: invoke `get_app_snapshot`, subscribe to `boru://ui-event`, then replay from the snapshot cursor via `replay_ui_events`; on `boru://resnapshot-required`, fetch a fresh snapshot. Add explicit `UiEvent::PeerUpserted { peer: PeerProjection }` and `PeerRemoved { peer_id }` (or a single upsert carrying an explicit inactive state); revisions/cursor remain the ordering contract. Tauri commands accept user intents only; Rust validates and performs them, JS never calls network primitives.

## Planned touch points

1. `src/snapshot.rs` — serializable DTOs and snapshot collection/projection.
2. `src/desktop_runtime/` (runtime module) — subscribe to existing `DiscoveryService::peer_updates`, connectivity store changes/observations, and friend/presence data; apply policy and emit typed `UiEvent`s. Exact collector placement must use the runtime's existing ownership handles; avoid a second networking stack.
3. `src/ui_events.rs` — typed peer projection events in the journal.
4. `desktop/src-tauri/src/lib.rs` — expose snapshot peer data and forward serialized journal event payload (the current envelope only carries cursor metadata; React must receive event data along with envelope).
5. `desktop/src/` React bridge/types/store — invoke snapshot/replay and subscribe; pure rendering only. Locate exact React consumer when implementation begins (`desktop/src` is the frontend tree).
6. `src/control_plane/connectivity.rs`, `src/discovery_service.rs`, `src/chat_core/net_event.rs`, `src/bin/boru/app.rs` — reference/adapter integration only if the desktop runtime cannot consume the existing canonical events; do not fork transition logic or change Iced semantics.

## Compatibility and invariants

No networking, cryptography, identity/key handling, discovery wire messages, or stored user-data formats change. No new persistence is required for projections; snapshots/events are derived runtime views. Rust remains authoritative for discovery/connectivity/presence policy and all security decisions; React is an untrusted presentation/client layer. Iced behavior remains intact and is not made dependent on React/Tauri.
