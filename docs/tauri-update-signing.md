# Tauri updater signing and release workflow

Boru's Tauri desktop build uses `tauri-plugin-updater`. Its updater configuration pins a Minisign public key and points clients at the GitHub Releases `latest.json` manifest. The updater verifies the signature of a downloaded bundle against that configured public key before installation; a missing signature or one made with another key must fail verification. The updater is separate from the Iced binary and does not alter its networking, identity, crypto, or profile data.

## Production key provisioning (maintainer action)

1. On a trusted maintainer workstation, generate the updater keypair with the Tauri CLI (`pnpm exec tauri signer generate --write-keys <secure-path>`). Choose a strong private-key password. Never use `--verbose`, shell tracing, or command-line password arguments.
2. Copy the generated public key into `desktop/src-tauri/tauri.conf.json`'s `plugins.updater.pubkey` and commit that public value. Public keys are not secrets.
3. Store the private key file contents as the GitHub Actions repository secret `TAURI_SIGNING_PRIVATE_KEY`; store its password as `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Use repository settings → Secrets and variables → Actions → New repository secret. Do not paste either value into an issue, task, workflow YAML, terminal command, or log. Restrict release workflow dispatch to trusted maintainers and protect release tags/branches.
4. Rotate by generating a new pair, changing the committed public key, and ensuring the release pipeline uses the matching encrypted private key before publishing any update. A client pinned to the old key cannot accept bundles signed by the new key.

The checked-in public key currently belongs to a disposable staging key generated outside the repository. It is not a production trust root. Before a production release, replace it with the production public key and provision its matching private key/password as the two GitHub Actions secrets above. The staging private key is not in the repository.

## GitHub Actions publishing gate

The Tauri desktop publisher is `.github/workflows/tauri-release.yml`. It is manually dispatched and creates a draft GitHub Release by default. A maintainer must explicitly select a non-draft release, and set the repository Actions variable `BORU_TAURI_UPDATER_PRODUCTION_READY=true` only after installing the production public key in the Tauri config and provisioning the matching `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` repository secrets. The workflow fails closed on non-draft publishing unless this gate is set. The current checked-in key is staging-only, so production publishing is not safe yet.

## Build/release rules

For the supported Tauri targets (Linux x86_64 and Windows x86_64 only), invoke the Tauri bundler with `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` supplied only through the process environment from GitHub Actions secrets. macOS is out of scope. Keep the shell's xtrace disabled (`set +x`), never print the environment, and do not echo secret values or dump signing command arguments. The `tauri-apps/tauri-action` step uploads signed bundles and the updater manifest (`latest.json`) to the GitHub Release; matrix jobs are serialized to avoid concurrent writes to that release. Use a draft release for staging; publish only after checking that the manifest references the matching assets and that the key used matches the pinned public key. The updater endpoint is intentionally `releases/latest/download/latest.json`.

Do not make updater availability a startup prerequisite: the application must remain usable offline. Do not configure updater scripts to modify/delete the app data directory. Failed update activation/rollback is addressed separately; this configuration only provides signed artifact verification and distribution metadata.

## Staging verification

With a disposable test key, create one valid signed updater bundle and verify it is accepted by the updater. Then test (a) the same bundle with its signature removed and (b) a bundle signed by a different test key; both must be rejected before installation. Never use a production signing key for these negative tests. Keep the test private key outside the repository and out of logs.
