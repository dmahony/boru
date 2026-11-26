# Privacy onboarding copy — PROVISIONAL

This document is the copy inventory and verification map for privacy/consent copy shown by the desktop identity gate and onboarding. It is informational, not a legal policy. The UI obtains every string from the `onboarding.privacy.*` locale keys; English and French dictionaries are `src/bin/boru/locales/{en,fr}.json`.

| Locale key | Claim / UI meaning | Code verification location |
| --- | --- | --- |
| `onboarding.privacy.title` | Privacy information | Rendered by `desktop/src/privacy-onboarding.tsx` and IdentityGate. |
| `onboarding.privacy.intro` | PROVISIONAL notice and scope | Rendered by the shared component. |
| `onboarding.privacy.network` | Peer-to-peer connections and participant message exchange | `src/bin/boru/` networking/gossip room and direct-message paths; confirm exact transport behavior before changing copy. |
| `onboarding.privacy.storage` | Profile and application data stored locally | `desktop/src-tauri/src/persistence.rs` and profile persistence paths. Verify all data classes before expanding this claim. |
| `onboarding.privacy.relay` | Relay may forward encrypted transport traffic | `ENCRYPTION.md` and Iroh QUIC/relay transport configuration. |
| `onboarding.privacy.identity` | Identity creation and secret key handling | Desktop identity creation/select commands in `desktop/src-tauri/` and the profile/key persistence implementation. |
| `onboarding.privacy.privacy_link`, `onboarding.privacy.hide`, `onboarding.privacy.continue` | Interface controls only | Rendered by IdentityGate and the onboarding component; no factual privacy claim. |

The statements intentionally avoid claiming anonymity, universal end-to-end encryption, retention limits, or compliance. Before treating this copy as final, verify each listed implementation path against the current code and obtain owner review.
