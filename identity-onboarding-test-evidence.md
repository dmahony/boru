# Identity/onboarding test evidence

Executed on DEBSRV after syncing the complete worktree to `~/boru-build/t_acd95a50/src`:

```text
cd ~/boru-build/t_acd95a50/src/desktop && pnpm test
Test Files  12 passed (12)
Tests       42 passed (42)
Duration    3.83s
```

Added test: `desktop/src/startup.test.tsx` exercises explicit onboarding creation with a display name, checks no network/connect/join IPC is invoked, and asserts secret/private-key/seed phrase patterns do not appear in the rendered DOM or captured console errors. Existing tests cover unchanged public endpoint ID when opening an existing profile, no implicit creation for no-identity startup, safe IPC error rendering, and privacy copy.

## Initial attempt (superseded)

The initial attempt was on the wrong checkout and recorded the following gap; this is superseded by the retargeted coverage below. Coverage gap observed in that checkout: no React UI/components or command wiring for join-by-ticket or alias setup were found under `desktop/src`; the offline test used mocked IPC and did not prove Rust-side persistence.

## Retargeted coverage on onboarding/base

This worktree was retargeted to commit `e47618550` (`onboarding/base`), where the join-ticket, alias setup, onboarding store, and privacy information flows are present. The previous UI tests were cherry-picked, then the startup test was tightened to inspect IPC response values, rendered DOM, DOM data attributes, and captured console errors for secret-key / private-key / mnemonic / seed-phrase markers. It also resets the onboarding store between tests to prevent state leakage from the previous case.

Verified on DEBSRV (`ssh debsrv`) after syncing this worktree:

```text
cd ~/boru-build/t_acd95a50/src/desktop
pnpm typecheck     # passed
pnpm test          # Test Files 12 passed (12); Tests 44 passed (44)
pnpm build         # passed
cd ../src-tauri
cargo test --lib join_ticket_tests -- --nocapture
                   # 1 passed
cargo test --lib profiles_index::tests -- --nocapture
                   # 5 passed
```

Coverage includes existing-profile routing with exact endpoint ID preservation; explicit confirmation before profile creation; no network/connect/join IPC during the offline onboarding UI; join-ticket display, validation and sanitized error mapping; alias setup validation, normalized submission and safe feedback; privacy information copy; and startup's no-identity/no-auto-create behavior. No product networking, cryptography, identity creation, or persisted user-data behavior was modified. The offline React test uses mocked Tauri IPC, so it does not claim to prove a real Rust runtime's offline persistence. Rust alias-index persistence and ticket-decoder sanitization are covered by their existing unit tests; end-to-end runtime-restart persistence/join behavior is not exercised here.
