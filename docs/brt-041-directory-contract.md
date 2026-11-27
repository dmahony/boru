# BRT-041 public room directory contract

**Status:** normative DTO and Tauri IPC contract; data-source and command implementation are out of scope here. These names and JSON keys are stable for the UI/implementation handoff.

## Rust DTOs

Define these Tauri-facing types in `desktop/src-tauri/src/bridge/dto.rs` (or an equivalent module re-exported there). Derive `Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize` as applicable.

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Availability { Available, Stale, Offline }

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomCard {
    pub room_id: String,
    pub name: String,
    pub topic: Option<String>,
    pub member_count: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryQuery {
    pub name: Option<String>,
    pub topic: Option<String>,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryResult {
    pub rooms: Vec<RoomCard>,
    pub availability: Availability,
    pub updated_at_ms: Option<u64>,
    pub total: u32,
}
```

`RoomCard` metadata is intentionally limited to fields in the requested card contract and existing room snapshot metadata: canonical room identifier, name, optional topic, and optional participant count. `memberCount` is approximate/source-reported and may be null when the source has no count; it is not a claim about verified live members. Do not expose invite/join tickets, peer identities, credentials, or secrets. Do not add `description`, `lastActivityAtMs`, or other fields without a separately versioned contract decision.

## Tauri command and payload

Expose exactly one directory query command: **`search_public_rooms`**. Its Rust command input is `query: DirectoryQuery`; its successful return is `Result<DirectoryResult, AppError>`. Register it in both the test `command_handler` and production `Builder::invoke_handler` lists. The command accepts one camelCase JSON object argument named `query`:

```json
{"query":{"name":"music","topic":"jazz","limit":25,"offset":0}}
```

All four query fields are optional and may be omitted or null. Empty/whitespace-only filters mean “no filter”; trim filter values before matching. Match `name` and `topic` independently as case-insensitive substrings, and when both are supplied require both matches. Apply filtering before pagination. Default `limit` is 50; clamp requested limit to 1–100 (a request of zero is treated as the default 50); default offset is 0. `total` is the count of all filtered rows before pagination. Results have deterministic ordering supplied by the directory source (stable `room_id` ascending is the fallback rule). The command returns the following camelCase JSON shape:

```json
{
  "rooms": [{"roomId":"<canonical-id>","name":"Music room","topic":"jazz","memberCount":42}],
  "availability":"available",
  "updatedAtMs": 1795750000000,
  "total": 1
}
```

Nullability is explicit: unknown `topic`, `memberCount`, or `updatedAtMs` serialize as JSON `null`, not an omitted key. `rooms` is always an array and `total` is always numeric. With no matches the successful response is `rooms: []`, `total: 0`; emptiness is not an error and does not imply offline status.

## Availability, freshness, and errors

The source/cache layer records the time of its most recent successful directory refresh as Unix epoch milliseconds. The freshness TTL is **60 seconds**. At query time:

- `available`: a successful refresh is no more than 60 seconds old; return matching results from that current dataset and its refresh timestamp.
- `stale`: refresh is older than 60 seconds or a refresh attempt failed, but a previously successful cached dataset exists; return matching cached rows with its original `updatedAtMs`. Never label stale rows available.
- `offline`: there is no usable successful dataset (initial fetch/source unavailable and no cache). Return a successful empty result (`rooms: []`, `total: 0`, `updatedAtMs: null`, `availability: "offline"`). This is an explicit offline fallback, not an error and not a fabricated empty online directory.

A valid fresh dataset containing zero rooms is `available` with an empty array. A valid stale dataset whose filter matches nothing is `stale` with an empty array. Availability describes source freshness, not whether the query matched. `AppError` is reserved for malformed/unprocessable IPC or unexpected internal failures; ordinary source unavailability must use the `offline`/`stale` result contract, while a successful empty query must never become an error. Query DTO values are structurally simple; reject out-of-range integer representations/invalid payload types through normal Tauri deserialization/error handling.

## Explicit scope boundaries

This contract defines DTOs and IPC semantics only. It does **not** implement or choose a public listing transport, networking/discovery protocol, cryptography/signatures, identity or authorization policy, or storage/cache technology. Those concerns belong to separately scoped work. Do not treat locally joined `AppSnapshot.rooms` as a public directory source or infer public membership from live gossip neighbors. Do not alter Iced discovery or room behavior as part of this Tauri contract.

## Coordination with UI parent `t_89f9f34d`

Final names for UI integration:

- Tauri command: `search_public_rooms`, invoked with `{ "query": DirectoryQuery }`.
- Query DTO: `{ name: string | null, topic: string | null, limit: number | null, offset: number | null }` (keys optional on input; camelCase has no effect on these names).
- Result DTO: `{ rooms: RoomCard[], availability: "available" | "stale" | "offline", updatedAtMs: number | null, total: number }`.
- Card DTO: `{ roomId: string, name: string, topic: string | null, memberCount: number | null }`.

The UI should consume availability separately from query emptiness and can display stale/offline messaging from this field. **Iced behavior will not change.** Existing Tauri `list_rooms` remains the local joined-room API and is not renamed or redefined by this contract.
