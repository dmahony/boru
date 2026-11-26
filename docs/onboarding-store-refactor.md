# Onboarding store and screen refactor contract

## Scope and source status

This is an audit of the frontend sources available on the task branch (`wt/t_754226ba`). Important integration discrepancy: `desktop/src/onboardingStore.ts` and its test are **not present in this branch's working tree** (`git show 6b07fa116:desktop/src/onboardingStore.ts` was used to inspect the shared-store implementation; commit `6b07fa116` is in other branches, not this task branch). The store API below is therefore the exact API in that commit. Before applying screen refactors, ensure that commit is integrated and verify the implementation has not changed.

The requested dedicated join-by-ticket and alias setup screens do not exist in `desktop/src/main.tsx` or elsewhere in `desktop/src`. The current React onboarding UI is one `IdentityGate`; it handles startup/profile selection/creation and includes an optional privacy disclosure. There is no React ticket input/join IPC path. Do not describe Iced screens or the proposed IPC contract as existing React screens.

## (a) Shared store API summary

Source inspected: `desktop/src/onboardingStore.ts` at commit `6b07fa116`.

- Exports `ONBOARDING_STEPS = ["join-ticket", "alias", "privacy"] as const`, `OnboardingStep`, `OnboardingValidation` (`"unknown" | "invalid" | "valid"`), `OnboardingState`, `OnboardingValidation` and `OnboardingStep` types, `firstIncompleteStep`, `guardOnboardingStep`, `onboardingStore`, and `useOnboardingStore`.
- `OnboardingState`: `step: OnboardingStep`; `ticket: string`; `alias: string`; `privacyAcknowledged: boolean`; `validation: Record<OnboardingStep, OnboardingValidation>`; `complete: boolean`.
- Initial values: step `join-ticket`, empty ticket and alias, privacy false, all validation `unknown`, complete false.
- Store methods: `getSnapshot()`, `subscribe(listener)` (returns unsubscribe), `setTicket(ticket)`, `setAlias(alias)`, `acknowledgePrivacy(acknowledged)`, `setValidation(step, validation)`, `navigate(requested)` (returns actual guarded step), `reset()`.
- Hook: `useOnboardingStore<T>(selector: (value: OnboardingState) => T): T`, implemented with React `useSyncExternalStore`.
- Validation helpers are status/guard helpers only; **there are no ticket/alias format validators and no user-facing validation message mapping**. `firstIncompleteStep` returns earliest non-`valid` step or null. `guardOnboardingStep` redirects requests past the earliest incomplete step; if all steps valid it allows requested step. `navigate` applies this guard.
- Persistence: none. It is an in-memory module singleton. Ticket and alias are neither localStorage/sessionStorage nor backend-persisted by this store. No storage API or persistence action is exported.
- Navigation: store holds current step and exposes guarded `navigate`; it does not expose next/back helpers. A screen can request an ordered step via `navigate`; the guard enforces only forward/deep navigation relative to validation state.

## (b) Per-screen inventory and mapping

| Screen / current source | Local state and behavior observed | Store destination / refactor disposition |
|---|---|---|
| Join by ticket — **no React screen exists** (`desktop/src/main.tsx` has no ticket field, join handler, or route; no `join_room_ticket` invocation found in the desktop source) | No local React state, validator, persistence call, next/back handler, route push, or screen guard to migrate. `docs/onboarding-port-spec.md` describes Iced behavior, not this frontend. | When the actual screen is integrated, ticket draft maps to `OnboardingState.ticket` / `setTicket`; step to `step` / `navigate`; completion/validation status to `validation["join-ticket"]` / `setValidation`. The store currently has no ticket validator or message mapper (gaps below). Do not invent an IPC call or persistence behavior in this refactor. |
| Alias setup — **no separate React screen exists**; current alias field is in `IdentityGate` (`desktop/src/main.tsx:220, 248-249, 259`) | `displayName` is component `useState("")`; input uses `maxLength={80}`; create trims it and sends trimmed nonempty value, otherwise `null`, via `invoke("create_identity", { displayName: ... })`. No standalone alias validation, alias setter call, storage API, or next/back route. Backend command performs identity creation; this is not the proposed separate alias update screen. | A wizard alias draft maps to `OnboardingState.alias` / `setAlias`; step to `step` / `navigate`; status to `validation.alias` / `setValidation`. The existing `IdentityGate` profile-creation lifecycle and its `busy`, `error`, `startup`, `profiles`, `active`, and confirmation state are not represented by this onboarding store and should not be silently moved into it as part of a screen-only refactor. Keep identity creation/backend persistence distinct unless scope explicitly changes. |
| Privacy disclosure (constraint: do not modify) — inline in `IdentityGate` (`main.tsx:225, 264-265`) | `privacyOpen` is local `useState(false)`, toggling display of hard-coded disclosure copy. This is an expansion toggle, not an acknowledgement; there is no persistence. | Store has `privacyAcknowledged` / `acknowledgePrivacy` and privacy validation status, but that is semantically different from current `privacyOpen`. Do not migrate/change this constrained screen or equate opening the disclosure with acknowledgement. |

Current `IdentityGate` local state inventory (for accurate boundary): `startup`, `profiles`, `displayName`, `confirmCreate`, `active`, `busy`, `error`, `privacyOpen`. Only `displayName` corresponds to the onboarding alias draft. The remaining values represent startup/profile lifecycle, async operation state, confirmation UI, error presentation, or privacy disclosure UI; the shared onboarding store has no corresponding fields/actions. `WorkspaceApp`'s local UI state is outside onboarding.

Persistence and navigation summary: there are no browser storage calls in either requested React screen because those screens are absent. In current `IdentityGate`, profile operations use Tauri `invoke` (`get_startup_state`, `list_profiles`, `select_identity`, `create_identity`); these are backend lifecycle operations, not localStorage. `active` switches rendering to `WorkspaceApp`; there is no router, URL route push, or screen next/back flow. `update_alias` is not called by this component.

## (c) Store gaps to resolve for the actual screen refactors

1. **Integrate the store source into the shared branch/worktree** before consumers import it; it is absent from this task branch's working tree despite existing in commit `6b07fa116` elsewhere.
2. Add pure, screen-agnostic ticket validation and alias validation helpers only after their precise frontend contracts are decided. Current store only records `unknown/invalid/valid`; it cannot validate values or produce errors. Ticket parsing and authorization remain backend responsibilities; client validation must not pretend to replace them.
3. Add a shared exact error-message mapping or documented validator result contract so both consumers surface consistent copy. No validator/error string API currently exists.
4. If refactors require explicit `next`/`back`, store has only `navigate(step)`. Add a shared helper only if desired; ordered step constants exist, but current back-navigation policy is not separately encoded.
5. Store persistence is absent. Current commit implements transient in-memory drafts. This is compatible with preserving values while mounted/navigating between steps, but not app restart. Do not add storage implicitly; ticket material should not be persisted without an explicit security decision.
6. Alias semantics need one authoritative rule before adding validation: current React creation trims and maps blank to `null`; existing backend setter and historical design docs have distinct length/blank behavior, and max-length controls differ. Do not add uniqueness validation (there is no code evidence for any uniqueness backend contract).
7. Store lacks profile startup/selection/creation, busy/error, and confirmation state. These belong to identity lifecycle, not necessarily this wizard store; retain them in the component/service unless a separate decision expands scope.

## (d) Exact user-facing error strings to preserve

Strings below are verbatim from currently observed source. The desktop screen strings are actual React strings; ticket strings are current Iced/localization copy included as compatibility reference only, because no React ticket screen exists. Preserve placeholders exactly.

**Current React `IdentityGate` (`desktop/src/main.tsx`):**

- `Boru couldn't check your saved profiles.`
- `Boru couldn't open that profile. Nothing was changed.`
- `Boru couldn't create a profile. Nothing was changed.`

**Ticket join compatibility copy (`src/bin/boru/locales/en.json` and `src/bin/boru/app.rs`; not currently surfaced by a React screen):**

- `Paste a ticket before joining a room.`
- `Invalid ticket: {error}`
- `This ticket is for the discovery service, not a chat room.`
- `Invalid recipient-bound invitation: {error}`
- `Invalid owner-bound invitation: {error}`

The last two are formatted in Rust with the parser error substituted for `{error}`. The standard `Invalid ticket: {error}` is also a format pattern, not a literal fixed error. No alias-specific user-facing validation error exists in the current React alias field; do not invent one and claim it is existing copy.
