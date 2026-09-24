# Boru profiles/newsfeed release report

Date: 2026-09-24

## Verified in this checkout

- The existing persistent Boru identity, profile wire, friends store, SQLite migration runner, chat/file/call paths, and Iced home/profile surfaces were reused.
- The local social service persists posts through the managed SQLite database, allocates an author sequence, deduplicates request IDs, filters home feeds to the local author plus accepted feed-visible friends, and applies terminal author-only deletion tombstones.
- Home and profile projections use the same `SocialService` read path and hide deleted posts.
- Profile presence continues to use the existing profile update path; no second identity or transport was introduced.
- GUI binary compilation passed remotely with `/home/dan/bin/rb check --features gui --bin boru --quiet`.
- Focused social tests passed remotely with `/home/dan/bin/rb test --lib social --no-fail-fast -q`: 6 passed, 0 failed.
- Added `social_protocol` as the single versioned, domain-separated wire contract: bounded capability/recent/changes/ack frames, signed create/delete events, strict version/signature checks, and response limits. `/home/dan/bin/rb test --lib social_protocol --no-fail-fast -q`: 3 passed, 0 failed.
- Added SQLite schema v30 durable social-sync outbox rows with idempotent enqueue, due-row reads, retry bookkeeping, and stored-ACK completion. Signed remote events are verified and accepted only from accepted friends before being applied idempotently to the local timeline.
- Registered the social ALPN in the desktop router and added a bounded QUIC request/response handler. Incoming peers must be accepted friends; publish events are signature-checked and applied before a stored acknowledgement is returned, while recent pages are signed from the existing local projection.
- Added the durable outbox worker: queued signed events are sent over the existing accepted-friend addresses and an outbox row is marked acknowledged only after a matching stored ACK. ACK handling also supports durable key-based completion when a protocol acknowledgement arrives without the worker row id.
- History recovery now honors the requested author sequence and emits terminal delete tombstones. Focused transport-contract tests cover accepted-friend signed publish + ACK, non-friend denial, and delete tombstone catch-up.

## Known release gaps

The first-release gate is not met by this checkout. Private social-image transfer, owner composer/post/delete actions, feed pagination/mute controls, and the full two-peer restart/reconnect acceptance matrix remain incomplete. The current UI is still a read-only projection of locally committed social rows.

These gaps are intentionally recorded rather than represented as delivered functionality. The current implementation must not claim offline author-history availability or private image availability until those paths are implemented and tested.

## Existing verification caveats

- `just` is unavailable in the build environment, so the documented `just check-gui` recipe could not be used.
- GUI compilation emits many pre-existing unused/dead-code warnings; it completed without errors.
- `/home/dan/bin/rb test --lib social_sync --no-fail-fast -q`: 2 passed, 0 failed.
- `/home/dan/bin/rb test --lib social --no-fail-fast -q`: 9 passed, 0 failed.
- The full library suite is not a bounded social verification command and includes long-running existing integration tests; the focused social test command above is the evidence for this slice.
