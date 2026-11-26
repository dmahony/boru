# Desktop onboarding/navigation audit and target spec

**Scope:** React/Tauri desktop onboarding only. This is an audit/spec; no source code changed. `src/` Iced/Rust is read-only and is not part of the follow-up UI changes.

## Current implementation (2026-11-27)

- **App entry / route:** `desktop/src/main.tsx` exports `App`, rendered by `createRoot` in the same file. `App` mounts `IdentityGate`; `IdentityGate` owns startup routing. `probe()` invokes `get_startup_state`; `no_identity` displays the onboarding panel, `existing` loads profiles, `selected` or explicit `select`/`create` sets `active`, and `active` renders `WorkspaceApp`. This is conditional component rendering, not a URL router.
- **Alias setup:** There is no separate alias screen component. The no-identity branch in `IdentityGate` renders a controlled display-name input, held in local React `displayName` state. “Create profile” opens an explicit confirmation; `create()` sends the trimmed value or `null` to `create_identity`. Existing-profile selection is also handled in `IdentityGate`. Framework/language: React + TypeScript/TSX (Vite/Tauri desktop frontend).
- **Privacy information:** There is no separate privacy screen/route. `privacyOpen` in `IdentityGate` toggles inline copy in the same card. It has no forward/back navigation. The UI has no cancel/exit onboarding action or unsaved-data confirmation today.
- **Shared store:** No shared onboarding store exists. `desktop/src/uiStore.ts` is a shared React external store for active conversation ID, sidebar visibility, and toast only; it has no onboarding fields/actions. Alias, confirmation, privacy disclosure, active status, startup and error state are local `IdentityGate` state. The alias is not persisted until profile creation.
- **Routing/deep links:** No onboarding-specific routing or deep-link handler is present in `desktop/src`; startup and profile commands are the sole route decision points in `IdentityGate`. `WorkspaceApp` has its own local section selector (`chats | media | settings`), not an onboarding router.
- **Backend boundary (read-only):** `desktop/src-tauri/src/identity.rs` implements identity IPC. Tauri registration is in `desktop/src-tauri/src/lib.rs`. These are Rust/Tauri, distinct from React navigation. Existing Iced startup behavior is separately in Rust (`src/bin/boru/main.rs`, `src/bin/boru/app.rs`).

## Documentation evidence: reset and persistence

- `README.md` describes Boru and its SQLite persistence, but makes **no onboarding reset/persistence promise**.
- `docs/onboarding-and-pairing-design.md` §3.2 proposes a one-time welcome overlay; user dismiss/action transitions to `onboarding_complete = true` (lines 123–161). §3.3 says “Got it” dismisses and is Esc-dismissible (lines 163–178); the implementation notes around line 530 say “Got it” sets `first_run = false`. This is proposed design for the Iced app, not a specification of the React onboarding draft's unsaved form data or a cancellation confirmation.
- `docs/desktop-identity-ipc-contract.md` distinguishes the Iced `first_run` heuristic (empty room history and friends; first action clears it) from identity presence. It also documents the identity startup/creation boundary. It does not specify React form-data persistence or reset-on-cancel.
- `docs/onboarding-port-spec.md` states there are no dedicated Iced alias/privacy onboarding screens and no respective commands; it says identity/profile persistence belongs to Rust and current display-name behavior is local/persisted through existing settings. It does not define onboarding draft persistence/reset.
- `src/user_profile.rs` (Rust implementation note, not an onboarding-screen contract) stores optional `onboarding_completed`, defaults absent to false, supports inference from existing data, and preserves an explicit false re-onboarding choice when loading legacy profiles. Treat this only as the documented backend completion flag behavior; it does not prescribe draft alias persistence.
- No `CONTRIBUTING.md` at repository root; `docs/CONTRIBUTING.md` has general contribution guidance, no onboarding state reset/persistence rule.

**Conclusion:** The docs define a completion/dismissal flag and distinguish it from identity existence, but do not direct persistence of partial onboarding input. Therefore follow-up work must not introduce durable storage for drafts or alter Rust identity/onboarding persistence. Keep draft values transient; reset them only on a confirmed discard, and retain them on navigation back.

## Target flow/state machine

Let `step ∈ {alias, privacy}`, `aliasDraft` be transient form data, and `confirmDiscard` be modal state.

| Event | Required transition |
|---|---|
| Start with no identity | `alias`, empty draft |
| Continue from alias | `privacy`, preserving draft |
| Back from privacy | `alias`, preserving draft exactly |
| Complete/continue from privacy | Invoke the existing explicit profile-create action with the draft under existing Rust/IPC validation and persistence rules; on success enter the existing post-onboarding destination (`WorkspaceApp`). Do not add an alternate completion flag or persistence path. |
| Cancel/exit from either step, draft empty | Exit onboarding without a discard prompt; use the existing app-level exit/navigation behavior (no new destination guessed). |
| Cancel/exit from either step, draft non-empty | Ask for confirmation before discarding. Cancel in the prompt keeps current step and draft; confirm clears transient draft and exits via the existing behavior. |
| Dismiss prompt | Equivalent to cancel; preserve draft. |

Privacy is an actual step in the target flow, not a second copy of alias navigation. Centralize step transitions and exit/discard decision in one owner/store; the privacy view must call those actions rather than reimplementing routing. “Empty” means no user-entered alias data under the existing alias representation; do not redefine trimming/validation semantics in this navigation change. This target applies only to transient onboarding draft reset; it does not authorize changing persisted identity, profile, or `onboarding_completed` behavior.

## File-level work list for follow-up implementation

1. **Shared onboarding state/navigation owner** — add `desktop/src/onboardingStore.ts` (or extend `desktop/src/uiStore.ts` only if the implementation task explicitly chooses that existing store). Own step, alias draft, and transition/discard actions; no disk/localStorage persistence. Add focused store tests, preferably `desktop/src/onboardingStore.test.ts`.
2. **Screen composition and entry routing** — modify `desktop/src/main.tsx` to render alias and privacy step components from the shared state, wire back/continue/cancel, and preserve `active -> WorkspaceApp` destination. Keep startup probe, profile selection, and explicit identity creation semantics intact.
3. **Screen extraction (if split into components)** — add `desktop/src/onboarding/AliasSetup.tsx` and `desktop/src/onboarding/PrivacyInfo.tsx`; privacy component contains copy and callbacks only, no duplicated route logic. If not split, keep both screen views in `main.tsx` and do not create empty placeholder files.
4. **Discard confirmation and styling** — use existing confirmation-dialog primitives in `desktop/src/dialogs.tsx` where appropriate; add onboarding-specific layout rules only in `desktop/src/style.css`. Tests should cover empty/nonempty exit, preserve-on-back, confirmed discard, and privacy completion routing (likely `desktop/src/onboarding.test.tsx` or existing startup tests).
5. **Bridge contract:** No Rust or Tauri changes are needed for navigation. If the existing alias creation IPC cannot support the required behavior, stop and write a separate contract task; do not silently modify Rust in this UI task.

**Must not touch for the navigation-only follow-up:** `src/**` (Iced/networking/Rust), `desktop/src-tauri/**` (Rust IPC/runtime), identity storage formats or migration files, profile/identity persistence semantics, `onboarding_completed` semantics, ticket/join/networking behavior, or unrelated workspace navigation. Do not persist alias drafts to SQLite, JSON, localStorage, or a new backend field. No source files were modified in this audit.