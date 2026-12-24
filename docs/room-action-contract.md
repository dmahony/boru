# Shared room action contract (inventory-based)

This is a frontend/service contract for the seven requested actions, not a claim that the backend already implements them. Current checkout evidence: `desktop/src-tauri/src/lib.rs` registers `list_rooms`, `send_message`, `mark_read`, and `commands::open_room::open_room`; `desktop/src/room-client.ts` has wrappers for those existing commands. No create/join/leave/kick/ban/change-role/list-members command, DTO, or corresponding membership UI was found. `open_room` internally subscribes via the room runtime; it is not a dedicated join command. `list_rooms` returns the canonical snapshot projection.

## Shared contract

TypeScript wrappers belong in `desktop/src/room-client.ts`; shared asynchronous state/actions belong in a room service/store module consumed by `desktop/src/main.tsx`/`RoomView` (currently the component owns selected room, messages, loading/error, and invokes IPC inline). Preserve the snapshot shape `AppSnapshotDto.rooms: RoomDto[]` and unread projection (`desktop/src/contract.ts`); after successful mutations, refresh/replace from canonical snapshot/list result and preserve existing room selection and unread behavior. Do not add local durable membership state.

Normalize rejected IPC operations to `{ code: string; message: string }`, mapping Rust `AppError` variants (`Conflict`, `InvalidParam { field, reason }`, `NotFound { entity, id }`, `Db`, `Internal`, `Cancelled`) to stable codes `conflict`, `invalid_param`, `not_found`, `db`, `internal`, `cancelled`; keep user-safe message and do not expose raw internals. In TS, normalize invoke rejection in the shared action boundary; existing Rust `AppError` currently serializes through Tauri and no room-action-specific normalization exists.

| Action | Typed TS wrapper (proposed signature) | Existing Rust/IPC mapping | In-flight flag | Optimistic update + rollback? |
|---|---|---|---|---|
| `createRoom` | `createRoom(request: CreateRoomRequest): Promise<RoomSummary>` | **Missing.** No create command/DTO registered in `desktop/src-tauri/src/lib.rs`; no mapping to existing `list_rooms`/`open_room`. | `creatingRoom` | No. Add room only after command succeeds and canonical projection refreshes; no valid provisional ID/summary exists. |
| `joinRoom` | `joinRoom(request: JoinRoomRequest): Promise<RoomSummary>` | **Missing dedicated command.** `open_room({ conversationId: string })` invokes the runtime join internally, but is a history/open operation, not a ticket/admission API; do not alias it as join. | `joiningRoom` | No. Membership should only appear after authoritative success/projection update; rollback unnecessary. |
| `leaveRoom` | `leaveRoom(conversationId: string): Promise<void>` | **Missing.** No leave IPC command; `RoomClient.subscribe` is a helper and has no leave counterpart. | `leavingRoom` | No. Preserve selected room and list until success; then reconcile snapshot, clear selection only if absent. |
| `kickMember` | `kickMember(request: ModerateMemberRequest): Promise<void>` | **Missing.** No moderation command or DTO. | `kickingMember` | No. Do not remove member optimistically; membership authorization is server/room authoritative. |
| `banMember` | `banMember(request: ModerateMemberRequest): Promise<void>` | **Missing.** No moderation command or DTO. | `banningMember` | No. Do not remove member optimistically; reconcile from authoritative member list after success. |
| `changeMemberRole` | `changeMemberRole(request: ChangeMemberRoleRequest): Promise<void>` | **Missing.** No role command or DTO. | `changingMemberRole` | No. Keep displayed role until success, then refresh members; rollback is implicit because no speculative write occurs. |
| `listMembers` | `listMembers(conversationId: string): Promise<RoomMember[]>` | **Missing.** `RoomDto.participant_count` is only a count, not member data; no command registered. | `loadingMembers` | Not applicable; read-only. Replace member list only on successful response; retain prior list on failure. |

`CreateRoomRequest`, `JoinRoomRequest`, `ModerateMemberRequest`, `ChangeMemberRoleRequest`, `RoomSummary`, and `RoomMember` above are proposed TS-level names only. Their fields must be agreed alongside new backend command DTOs; do not infer them from this contract or issue invokes against nonexistent commands. For all seven actions return typed results/errors, set/reset the named flag in `finally`, and route invocation through the shared service rather than components.

## Files/modules and refresh behavior

- Backend registration/DTO/error serialization, once commands exist: `desktop/src-tauri/src/lib.rs`; existing low-level facade is `desktop/src-tauri/src/rooms.rs`. Current `AppError` is in the bridge layer (inventory: `desktop/src-tauri/src/bridge`); reuse it, do not add another error family.
- Typed frontend command boundary: `desktop/src/room-client.ts`.
- Store/action state and canonical snapshot reconciliation: add/extend a shared module under `desktop/src/` (no room-membership store currently exists); consume from `desktop/src/main.tsx` / `RoomView` rather than inline `invoke` calls.
- Snapshot DTO compatibility: `desktop/src/contract.ts`. Keep `rooms` and `unread` fields and refresh through the existing snapshot/bootstrap path; room selection/open should continue through `openRoom`, while new join/leave actions are distinct.
- Existing tests: `desktop/src/room-view.test.tsx` for component/service interaction; add action tests at the new shared module boundary.

No new networking, crypto, or identity code is required or permitted: actions should dispatch to existing/new IPC commands and rely on existing room runtime and identity context. The four lifecycle/moderation/listing command APIs are missing, so Rust and TS implementations must first agree and register those contracts; this note intentionally does not fabricate backend endpoints or payload fields.