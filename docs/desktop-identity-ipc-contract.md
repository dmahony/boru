# Desktop identity IPC contract

The desktop React onboarding screens use Tauri IPC for profile setup. This contract documents `join_ticket` and `set_alias` for the React desktop surface. At this revision, the onboarding component invokes `get_startup_state`, `list_profiles`, `select_identity`, and `create_identity`; the React source does not yet invoke `join_ticket` or `set_alias`. Requests use the command argument names shown; successful calls resolve with the response values below, while failures reject with a serialized error object containing a stable `code` and a user-safe `message`.

## `join_ticket(ticket)`

**Request payload**

```json
{ "ticket": "<room ticket string>" }
```

**Success response** — an object describing the decoded ticket:

```json
{ "kind": "<ticket kind>", "managedInvitation": false }
```

`kind` is the decoded room-ticket kind: `ManagedV2`, `ManagedV1`, or `Invitation`; `managedInvitation` is `true` for `ManagedV2` and `ManagedV1`. The command resolves only after joining the room. Repeating a join for a room already joined by this runtime is currently idempotent and succeeds; the `already_joined` error code is part of the IPC error vocabulary but is not emitted by this path today.

**Error codes**

| Code | Meaning |
|---|---|
| `invalid_ticket` | The supplied string cannot be decoded as a valid room ticket. |
| `ticket_unreachable` | The ticket decoded, but joining the room failed. |
| `already_joined` | The room is already joined. |
| `internal` | An internal runtime or worker failure prevented the join. |

## `set_alias(alias)`

**Request payload**

```json
{ "alias": "<requested alias>" }
```

**Success response** — the normalized alias string actually validated and stored, e.g. `"Ada Lovelace"` for an input containing surrounding and repeated whitespace.

**Error codes**

| Code | Meaning |
|---|---|
| `alias_invalid_chars` | The alias contains unsupported characters or has no letter/digit. |
| `alias_too_long` | The normalized alias exceeds 32 characters. |
| `alias_too_short` | The normalized alias is empty (fewer than 1 character). |
| `alias_reserved` | The alias matches a reserved word. |
| `alias_taken` | Another profile already uses the alias. |
| `internal` | Alias persistence or runtime handling failed. |

### Alias rules

- Trim leading and trailing whitespace, and collapse each run of internal whitespace to one ASCII space before validation and storage.
- Length is 1–32 Unicode characters inclusive, measured after normalization.
- Allowed characters are Unicode letters and numeric characters, ASCII space, hyphen (`-`), underscore (`_`), and period (`.`). At least one letter or numeric character is required.
- Reserved aliases are `system`, `admin`, `administrator`, `boru`, `root`, `support`, `security`, `moderation`, `moderator`, `official`, `help`, `me`, `you`, `everyone`, `all`, `here`, `channel`, `group`, `server`, and `relay`; matching is case-insensitive.
- Alias uniqueness is case-insensitive across profiles (and compares normalized whitespace).

Errors are sanitized: IPC returns stable codes and safe, generic messages rather than underlying runtime/storage details. The Iced frontend is deliberately unchanged; this contract applies to the desktop Tauri/React path.
