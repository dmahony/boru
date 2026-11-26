# Desktop identity IPC contract

The desktop React onboarding screens call the Tauri commands documented here. Requests use the command argument names shown; successful calls resolve with the response values below, while failures reject with a serialized error object containing a stable `code` and a user-safe `message`.

## `join_ticket(ticket)`

**Request payload**

```json
{ "ticket": "<room ticket string>" }
```

**Success response** — an object describing the decoded ticket:

```json
{ "kind": "<ticket kind>", "managedInvitation": false }
```

`kind` is the decoded room-ticket kind (for example, `Public` or `Invitation`); `managedInvitation` is `true` for ticket kinds other than an invitation. The command resolves only after joining the room.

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
