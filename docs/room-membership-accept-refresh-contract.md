# Room membership accept/refresh contract

## Current frontend boundary

The shipped desktop room list is the Iced sidebar, projected from
`ConversationStore` (`ConversationEntry`); there is not currently a Tauri/React
invite-accept or room-list refresh IPC. The room-history JSON path is legacy,
not authoritative: accepted membership must not be made durable by reviving
`rooms.json`.

## Identity and reconciliation

- A room row is identified by its `ConversationEntry.topic`. For managed groups
  whose epoch topic rotates, use the stable `group_id` reconciliation already
  implemented by `ConversationStore::upsert`.
- A successful accept/join may insert an optimistic `ConversationEntry` so the
  room appears immediately. It must be keyed by that same canonical identity;
  do not append an independent sidebar row.
- Membership persistence must complete successfully before the backend reports
  the accept as durable/successful. The persisted room record is authoritative
  on startup and every explicit reload/refresh.
- Reload reconciles persisted entries into the existing store using `upsert`;
  never concatenate persisted rows onto the current sidebar list. Same-topic
  persisted data replaces/reconciles the optimistic entry rather than creating
  a second row. Group epoch changes resolve by `group_id`.
- If persistence is still pending while a refresh races it, retain an entry
  only when the operation is explicitly tracked as pending. On persistence
  failure, surface the failure and clear/rollback the optimistic membership;
  do not let a stale optimistic row masquerade as durable state.
- Persisted conversation metadata (including display name and group metadata)
  must be available to the room projection; membership tables alone are not a
  replacement for the conversation record.

## Implementation and verification anchors

`ConversationStore::insert_or_update` and `ConversationStore::upsert` in
`src/conversations.rs` already provide topic-keyed idempotent updates and
stable-group-id reconciliation. SQLite is loaded by
`ConversationStore::load_from_sqlite` and saved with `save_to_sqlite`. The
invite accept handler is in `src/bin/boru/app/groups.rs`; it delegates joining
through `JoinFromTicket` in `src/bin/boru/app.rs`. Keep the optimistic insert,
join outcome, durable write, and error/rollback behavior aligned at those
boundaries. Backend implementations must expose persisted membership to the
same room projection on startup and refresh; do not invent a parallel frontend
API until one is introduced.

Relevant existing tests include `visibility_change_keeps_topic_identity_and_history`,
`visibility_round_trips_sqlite_persistence`, and conversation SQLite reopen
coverage in `src/conversations.rs`. A focused contract test should cover
optimistic insert → SQLite save/reload → same-topic reconciliation and assert a
single row with persisted metadata.
