# Desktop invitation registration requirements

This note records the operating-system registration needed for Boru invitation
links and `.boru-invite` files. It does not add handlers, alter CLI parsing, or
make an invitation join a room. The approved URI scheme is `boru://invite/...`;
`.boru-invite` is the invitation-file suffix. Registration only routes input to
the application. Boru must validate it and present the existing explicit
confirmation UI; opening a link or file must not create/join a room or mutate
membership.

## Current packaging boundary

The standalone Iced binary has no application installer or OS-registration
mechanism: `scripts/package-windows.sh` packages the executable and runtime
assets, not registry entries or an installer. The Tauri desktop package is
configured in `desktop/src-tauri/tauri.conf.json` with `bundle.active: true` and
`targets: "all"`, but currently declares no deep-link plugin, URI scheme, or
file association. A Tauri bundle target alone does not register either input
type. Do not tell users these associations are installed until the packaging
configuration and runtime event handling are actually shipped together.

## Platform requirements when packaging support is added

### Linux (freedesktop desktops)

Ship an application `.desktop` file with the package, using the installed Boru
executable as `Exec` and `%u` to receive a URI. Add `MimeType=x-scheme-handler/boru;application/x-boru-invite;` and install a shared-mime-info XML definition mapping
`application/x-boru-invite` to `*.boru-invite`. Update the MIME database and
install the desktop file with the package; systems may require refreshing the
desktop/MIME caches. For a user-local manual setup, install equivalent files
under `~/.local/share/applications` and `~/.local/share/mime/packages`, then
run `update-mime-database ~/.local/share/mime` and select Boru as the default
handler for `x-scheme-handler/boru` and `application/x-boru-invite` using the
desktop environment's default-application settings. The desktop entry must
forward both `%u` links and `%f` files if it supports file opening; do not put
both placeholders in a way that invokes multiple app instances for one input.

### Windows

The installer must register `boru` under `HKEY_CURRENT_USER\Software\Classes\boru`
(or the machine-wide `HKEY_LOCAL_MACHINE\Software\Classes\boru`) as a URL
Protocol and associate its open command with the installed Boru executable,
passing the URI as one quoted argument (`"%1"`). Register `.boru-invite` to a
Boru-specific ProgID and that ProgID's open command to pass the selected file
path as one quoted argument (`"%1"`). Use the installer/uninstaller to create
and remove only Boru-owned keys. The current Windows zip packaging script does
not perform these registrations; users of that archive would otherwise have
to install equivalent per-user registry entries themselves.

### macOS

The application bundle's `Info.plist` must declare `CFBundleURLTypes` with
`CFBundleURLSchemes` containing `boru`, and `CFBundleDocumentTypes` with the
`.boru-invite` extension and an appropriate Boru-owned document type/UTI. These
entries belong in the signed/notarized `.app` bundle produced by the macOS
packaging path. There is no current macOS installer or plist registration in
the repository, so do not present this as already configured.

## Safety and verification constraints

- Dispatch the delivered URI/file to the validated invitation ingress path;
  do not use registrations as an alternate CLI join/open command.
- Preserve normal shell/OS argument boundaries and let Boru reject malformed
  schemes, paths, contents, and oversized input. Never execute a file or treat
  its contents as a command.
- Receiving an input may stage safe invitation details for user confirmation;
  only the explicit confirmation action may proceed into existing join logic.
- Verify each packaged platform's generated desktop metadata/installer or
  bundle metadata, plus cold-start and already-running delivery. A manual
  association command is configuration only, not proof of input handling.
