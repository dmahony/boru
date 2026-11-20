# Tauri migration: data, identity, and protocol invariants

Status: binding safety contract for the Iced-to-Tauri/React frontend migration.

This document records the existing desktop contracts that the frontend swap must preserve. It does not authorize changing identity, protocol, storage, migration, or user-data behavior. Evidence was checked in `src/bin/boru/main.rs`, `src/data_dir.rs`, `src/storage/`, `src/store/`, `src/chat_core/protocol.rs`, `src/companion_protocol.rs`, and the referenced design documents. The actual SQLite schema in this checkout is v29; `docs/event-state-model.md` still says v25 and is stale on that point. `docs/message-storage-design.md` also has stale table/status detail in places; source migrations are authoritative.

## Non-negotiable invariants

1. **Do not regenerate or replace an existing identity.** Desktop node identity is the hex-encoded Ed25519 secret in `<data_dir>/secret_key.txt`, loaded by `load_or_generate_secret_key_at()` in `src/bin/boru/main.rs`. The corresponding Iroh public/endpoint identity must remain the same. Never make startup/reset a prerequisite to a frontend change; never copy a phone companion key over it. On Unix preserve the owner-only data-dir/file permissions (0700/0600).
2. **Do not silently select a new profile directory.** Data directory precedence is `--data-dir`, `BORU_DATA_DIR`, legacy `BORU_CHAT_DATA_DIR`, legacy-directory auto-detection, then XDG/OS default and `.boru` fallback. Preserve `src/data_dir.rs` resolution and legacy auto-migration behavior. A new frontend must invoke the same profile selection path and open the existing directory; it must not invent a parallel React/Tauri data root.
3. **Preserve the complete profile, not only `boru.db`.** The profile may include SQLite DBs, active JSON preferences/profile, legacy import sources, `files/`, `blobs/`, logs, and other runtime state. In particular, `message_store.db` still backs chat history in the current startup path. `boru.db` is authoritative for the newer storage domain; do not delete legacy files just because they are deprecated/read-only. Companion registrations are in the separate `message_store.db` schema (`device_registrations`, operation results and change/sync state), not inferred from UI state.
4. **Keep message identity byte-for-byte compatible.** Signed chat envelopes carry a stable 32-byte ID; `signed_message_id()` reads it and falls back to the legacy payload-derived ID for older envelopes. Message IDs, topic IDs, sender keys, hashes, timestamps, and signed bytes are durable/wire identifiers, not presentation fields. Do not derive replacement IDs from a UI/database row number or rewrite existing records during migration.
5. **Keep companion approvals and revocations intact.** Existing `device_registrations` rows bind registration ID, device ID, grant revision/scope and revoked state. No frontend migration may reset, re-register, revoke, widen scope, or rotate these values. Approval remains an explicit desktop action; desktop identity and companion-device identity remain separate.
6. **Do not change ALPNs, framing, signatures, or payload schemas as part of this frontend swap.** Existing ALPNs include `/iroh-gossip/1`, `/iroh-chat-inbox/1`, `/iroh-gossip-chat/whisper/1`, `/iroh-gossip-chat/friend-ping/1`, `/iroh-gossip-chat/backfill/1`, `/boru-file-catalog/1`, `/boru-file-access/1`, `/boru/companion/1`, and `/boru-tunnel/1`. Chat envelopes remain signed and preserve postcard compatibility, including trailing-field legacy deserialization rules. A protocol change requires a separately reviewed, versioned compatibility plan.
7. **SQLite migrations are forward-only.** Current `boru.db` schema is v29 (`CURRENT_SCHEMA_VERSION` in `src/storage/mod.rs`); migration steps are applied transactionally in `src/storage/schema.rs`. Never edit/reuse an applied migration version or lower schema version. Opening a DB newer than the binary is explicitly rejected. Preserve this fail-closed behavior.
8. **No implicit rollback by downgrading code against a migrated DB.** Once a newer binary migrates the DB, treat that DB as incompatible with older binaries unless compatibility is explicitly verified. Before upgrade, stop the app and take a complete backup. On failure, restore the pre-upgrade profile snapshot; do not attempt to reverse SQL migrations or delete the database. Do not run a newer binary against the only copy of a user's profile during development.
9. **Existing profiles must open in place without forced reset.** If the expected profile is not found or cannot be opened, show an actionable error and preserve all source files. Never automatically create a blank profile as a fallback that looks like a successful open.
10. **The Iced frontend remains usable throughout migration.** Keep its startup path, existing data access, and protocol behavior functional until a replacement is explicitly validated. UI changes are projections over existing storage and service boundaries; they are not permission to alter network, crypto, identity, companion authorization, or stored user data.

## Backup and restore runbook

Back up while Boru is fully stopped (including background workers); the profile contains multiple databases and files. Never copy only `boru.db` as a complete backup. Store the archive in a private location with access limited to the user: the SQLite DB and profile files are not generally encrypted at rest, and `secret_key.txt` is plaintext hex key material.

### Disposable-profile drill (safe, reproducible)

Run from the repo root with a disposable temporary directory, never a real profile:

```sh
set -eu
root="$(mktemp -d)"
profile="$root/profile"
backup="$root/profile-backup"
mkdir -m 700 "$profile"
printf 'drill-only-secret-key\n' > "$profile/secret_key.txt"
printf '{"drill":true}\n' > "$profile/user_profile.json"
mkdir -m 700 "$profile/files"
printf 'disposable payload\n' > "$profile/files/drill.txt"
cp -a "$profile" "$backup"
# Simulate accidental modification; restore from the saved copy.
printf 'changed\n' > "$profile/user_profile.json"
rm -rf "$profile"
cp -a "$backup" "$profile"
cmp "$profile/secret_key.txt" "$backup/secret_key.txt"
cmp "$profile/user_profile.json" "$backup/user_profile.json"
cmp "$profile/files/drill.txt" "$backup/files/drill.txt"
printf 'Disposable profile backup/restore drill passed.\n'
rm -rf "$root"
```

This validates filesystem backup/restore mechanics only; it deliberately does not claim SQLite consistency or application-open verification. For a real backup, stop the app first, then use a private destination and preserve metadata:

```sh
# Replace PROFILE and BACKUP with explicit, verified absolute paths.
tar --numeric-owner -cpf BACKUP.tar -C "$(dirname "$PROFILE")" "$(basename "$PROFILE")"
```

For transfer/storage outside the trusted host, encrypt the archive with an approved tool before uploading; do not put key files or an unencrypted archive in a public/shared location. Verify archive integrity (`tar -tf BACKUP.tar`) before removing any source copy.

Restore only with Boru stopped. Preserve the failed/current profile by renaming it aside; extract the complete archive to the exact intended profile parent and verify key file, database files, and content directories exist. Start the same or a newer compatible Boru version with the explicit `--data-dir PROFILE` (or matching environment) and confirm it opens the intended profile. Never restore a backup over a live profile. If the DB has already been migrated by a newer build, restore the complete pre-upgrade snapshot rather than downgrading against that DB.

## Migration and rollback boundary

- **Frontend-only work:** may add/replace presentation and IPC adapters, but must reuse profile resolution, existing Rust services, DB paths, and wire contracts. No data conversion is implied.
- **Schema change:** requires a distinct task/review, a new forward migration number, transactional upgrade tests on disposable fixtures and real prior-version fixtures, and updated schema docs. Keep old migrations immutable.
- **Rollback:** source/frontend rollback is safe only if no schema or persisted format changed. If any new version has migrated or rewritten persistent state, rollback means stop and restore the full pre-change backup (or use a proven forward-compatible binary); SQL downgrade is unsupported.
- **Compatibility guard:** newer-schema DB open must continue failing clearly rather than silently skipping or resetting data.

## Evidence boundary

Source inspection confirms the above paths and constants. A disposable full-profile backup/restore drill passed: created test-only `boru.db` and `message_store.db` with marker rows plus a fake key and file, copied the stopped profile, deleted the working copy, restored it, then verified both restored SQLite databases with `PRAGMA integrity_check = ok` and checked the marker rows and files. This does not claim a real user's archive, an SQLite hot backup, application-open verification, or successful GUI launch. No production profile was read, changed, or migrated for this task.
