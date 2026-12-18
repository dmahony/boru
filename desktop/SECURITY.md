# Desktop privilege and content-security audit

## Tauri window and plugins

The only configured window is `main`. `src-tauri/capabilities/main.json` is
its explicit capability: `core:event:allow-listen` and
`core:event:allow-unlisten`, needed by the event subscription for
`boru://resnapshot-required`. There are no Tauri plugins in
`src-tauri/Cargo.toml`; filesystem, shell, clipboard, opener, dialog, global
shortcut, notification, and updater plugins are not installed or granted.
The frontend does not call those APIs. Custom Rust commands are not granted
by a plugin permission; their availability is limited by the Rust
`invoke_handler` allow-list and their implementation-level validation.

The `main` window is the sole capability target. Do not add wildcard window
patterns or `core:default`; add a narrowly scoped permission only when a
reviewed feature requires it. The local Vite HTTP/WebSocket origins in CSP are
for development (`127.0.0.1:1420`) only; release content is packaged locally.

## Rust IPC command inventory

These are all commands in `generate_handler!` in `src-tauri/src/lib.rs` (and
its module-qualified entries), grouped by purpose. Their registration is an
explicit application-level allow-list:

- Read state: `get_bootstrap`, `get_app_snapshot`, `list_conversations`,
  `get_messages_page`, `get_contacts`, `get_network_status`, `get_settings`,
  `list_rooms`, `tunnel_list`, `get_startup_state`, `list_profiles`.
- Mutate chat/profile/settings: `send_message`, `mark_read`, `open_room`,
  `cancel_messages_page`, `update_settings`, `load_ui_preferences`,
  `save_ui_preferences`, `select_identity`, `create_identity`, `update_alias`,
  `replay_ui_events`, `revoke_tunnel`.
- Local service discovery: `scan_local_services` (explicitly scans local
  services; frontend-triggered, not exposed as a general-purpose network
  client).
- Media transfer: `media_begin_upload`, `media_write_chunk`,
  `media_finish_upload`, `media_read_chunk`, `media_cancel` (opaque
  window-owned handles, bounded chunks and content size enforced by the media
  registry).
- Test-only: `test_diagnostics_ping` is registered only with the
  `diagnostics-test` Cargo feature; that feature is not enabled by default and
  must not be enabled for distributable builds.

Each registered command remains callable by the trusted packaged frontend;
Tauri capability declarations are not authorization for these Rust handlers.
Handlers must validate identifiers, bounds, state, and ownership themselves.
Review any new handler for authorization and input validation before adding it
to `generate_handler!`.

## Content Security Policy

The configured policy denies remote scripts, objects, frames, form submission,
base-URI changes, and unlisted network connections. Scripts are same-origin
only. Inline styles are retained for React/theme styles; this is not permission
to execute inline scripts. Images are restricted to packaged assets, Tauri's
asset origin, data URLs and blob URLs (the latter are used for locally created
media previews). No arbitrary remote media scheme is allowed.

The current React UI renders message and metadata values through ordinary
React text nodes; it does not use `dangerouslySetInnerHTML` or parse user HTML
or Markdown. The only preview `img` URL is an object URL created from bytes
read through the bounded media IPC and revoked when replaced/unmounted. Do not
render user-controlled `href`, `src`, iframe, or HTML strings directly. If rich
text or external links are introduced, require an audited parser and a strict
scheme allow-list (no `javascript:`, `file:`, `data:` navigation, or custom
protocol) plus focused injection tests.

## Verification boundary

Configuration and source-level regressions are covered by
`tests/desktop_runtime.rs` and the frontend tests/build. They do not constitute
an OS-WebView exploit test, proof of key/file exfiltration resistance, or an
independent security review. Those remain required for full BRT-058 acceptance.
