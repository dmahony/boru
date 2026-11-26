# Onboarding store consolidation

The shared onboarding state, validation, and guarded routing live in `desktop/src/onboardingStore.ts`. Validation is intentionally UI-side; backend IPC remains authoritative for operations that require it.

| Concern | Single implementation (file:symbol) | Consumers |
|---|---|---|
| Onboarding defaults and state shape | `desktop/src/onboardingStore.ts:initialState`, `OnboardingState` | `IdentityGate`, `AliasSetup`, `JoinTicketForm` |
| Display-name normalization, alias validation and canonical error text/code sanitization | `desktop/src/onboardingStore.ts:normalizeAlias`, `validateAlias`, `ALIAS_ERROR_COPY`, `aliasErrorCode` | `AliasSetup` |
| Room-ticket normalization and empty-input validation | `desktop/src/join-ticket.ts:validateJoinTicket` | `JoinTicketForm` |
| Room-ticket IPC error sanitization and user-facing error strings | `desktop/src/join-ticket.ts:joinTicketErrorMessage`, `JOIN_TICKET_COPY` | `JoinTicketForm` |
| Validation status and completion tracking | `desktop/src/onboardingStore.ts:onboardingStore.setValidation`, `setTicket`, `setAlias`, `acknowledgePrivacy` | `IdentityGate`, `AliasSetup`, privacy onboarding, `JoinTicketForm` |
| Earliest incomplete step and guarded navigation | `desktop/src/onboardingStore.ts:firstIncompleteStep`, `guardOnboardingStep`, `onboardingStore.navigate` | Onboarding route consumers |
| React subscription to shared state | `desktop/src/onboardingStore.ts:useOnboardingStore` | `IdentityGate`, `AliasSetup`, `JoinTicketForm` |

## Intentionally screen-local

Transient UI state stays local: pending/busy indicators, current inline error display, successful-save feedback, confirmation-dialog visibility, startup/profile loading, and IPC orchestration. These are presentation/operation lifecycles, not duplicated onboarding state or validation rules. The alias editor is an account-settings surface and keeps its own field/error presentation state while using the shared onboarding alias draft and canonical validators. No browser storage persistence or hydration is implemented; the store is in-memory by design.
