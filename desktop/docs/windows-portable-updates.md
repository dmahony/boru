# Windows portable update contract

Boru's Windows durable updater consumes the Tauri updater's already-verified
`StagedUpdate` bytes. Never activate bytes from a plain HTTP download, an MSI or
NSIS installer result, or a path supplied by the UI. `stage_signed_update`
computes the digest from those staged bytes, materializes the candidate into a
new slot, and persists the activation intent before the launcher starts it.
Only the exact launched child can answer the challenge; confirmation is written
after the supervisor validates the child identity and challenge echo. A child
exit, timeout, interrupted IPC, malformed/missing response, or mismatched
challenge leaves the candidate unconfirmed and the journal selects
`known_good` on recovery.

## Portable ZIP layout

The updater payload is a ZIP with one root directory, `Boru/`, containing
`boru-desktop.exe` and its required runtime resources/DLLs. Paths must be
relative, UTF-8, unique under Windows case folding, and must not contain
traversal, drive/ADS separators, reserved device names, trailing dots/spaces,
or oversized files/archives. `update_bundle::materialize_windows_zip` enforces
these conditions and publishes into a fresh immutable slot; it does not replace
an existing slot. The `.bundle-digest` marker is the BLAKE3 digest of the exact
signed ZIP bytes. Keep that marker and all slot files private to the user's
application data directory.

## Release producer and metadata

Build the ZIP from the Windows portable executable plus its runtime files, with
exactly the `Boru/` root. Use the Tauri CLI's external minisign-based updater
signer (not an app-side signer): `tauri signer sign --private-key "$TAURI_SIGNING_PRIVATE_KEY" --password "$TAURI_SIGNING_PRIVATE_KEY_PASSWORD" Boru-windows-x86_64.zip`.
The environment variables above are placeholders supplied by protected CI
secret storage; do not check in the private key or put it in a developer
configuration file. The command's signature output must be attached to the
manifest entry for those exact ZIP bytes. Configure the matching Tauri updater
public key in the release build's `plugins.updater.pubkey` and configure the
updater endpoint in `plugins.updater.endpoints`. The signing key is the Tauri
updater key (not the Authenticode certificate used optionally for Windows
executable reputation).

The manifest JSON contract is:

```json
{
  "version": "2.0.0",
  "notes": "Release notes",
  "pub_date": "2026-12-24T00:00:00Z",
  "platforms": {
    "windows-x86_64": {
      "url": "https://updates.example.invalid/Boru-windows-x86_64.zip",
      "signature": "<Tauri signer output for the exact ZIP bytes>"
    }
  }
}
```

`version` is SemVer; `notes` is text; `pub_date` is RFC 3339 UTC; each
`platforms` entry carries the target-specific `url` and minisign `signature`.
The updater plugin verifies that signature before exposing a `StagedUpdate`.
The Windows materializer accepts only the resulting private-constructor
`VerifiedCandidate`, so raw downloads and installer outcomes cannot enter the
slot-activation path. CI should fail closed if either the ZIP or signature is
missing and should publish the manifest only after verifying that the URL
resolves to the bytes that were signed.

Publish the signed payload and a Tauri updater JSON document. The document's
`version` is the exact SemVer release, `notes` is release text, `pub_date` is an
RFC 3339 UTC timestamp, and `platforms` has the Tauri target key (for example
`windows-x86_64`) whose value contains `url` and `signature`. The `signature`
value is the Tauri-signing-tool output for the exact ZIP bytes, and `url` must
identify those same bytes. CI must fail if the target key, ZIP layout, or
signature is absent; it must not fall back to an unsigned artifact. Use a
test-only ephemeral keypair in producer tests and never publish it.

The production endpoint and public key are release infrastructure, so this
repository intentionally does not invent them. Until release owners provide
them, the portable producer is defined but not production-configured. MSI/NSIS
may remain available as conventional installers, but installer success is not
an AppReady health acknowledgement and cannot mark a durable slot confirmed.

## Configuration inputs

Release CI should provide the endpoint and public key through a reviewed
release-specific Tauri config overlay (or equivalent `TAURI_CONFIG` input),
and the private key/password through CI secrets. Keep the public key pinned in
the produced application and make CI verify the updater JSON against the
published ZIP before upload. Local/debug builds can omit updater configuration;
they must not claim that a release update is signed or health-confirmed.
