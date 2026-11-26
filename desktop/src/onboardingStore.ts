import { useSyncExternalStore } from "react";

export const ONBOARDING_STEPS = ["join-ticket", "alias", "privacy"] as const;
export type OnboardingStep = (typeof ONBOARDING_STEPS)[number];
export type OnboardingValidation = "unknown" | "invalid" | "valid";

export type AliasErrorCode = "alias_invalid_chars" | "alias_too_long" | "alias_too_short" | "alias_reserved" | "alias_taken" | "internal";
export const ALIAS_ERROR_COPY: Record<AliasErrorCode, string> = {
  alias_invalid_chars: "Use letters, numbers, spaces, hyphens, underscores, or periods.",
  alias_too_long: "Alias must be 32 characters or fewer.",
  alias_too_short: "Enter an alias to continue.",
  alias_reserved: "That alias is reserved. Choose another.",
  alias_taken: "That alias is already in use. Choose another.",
  internal: "Unable to save alias. Please try again.",
};

export function normalizeAlias(input: string): string {
  return input.trim().split(/\s+/u).filter(Boolean).join(" ");
}

export function validateAlias(input: string): AliasErrorCode | null {
  const alias = normalizeAlias(input);
  const length = [...alias].length;
  if (!length) return "alias_too_short";
  if (length > 32) return "alias_too_long";
  if (![...alias].some(char => /[\p{L}\p{N}]/u.test(char)) || [...alias].some(char => !/[\p{L}\p{N} ._-]/u.test(char))) return "alias_invalid_chars";
  if (["system", "admin", "administrator", "boru", "root", "support", "security", "moderation", "moderator", "official", "help", "me", "you", "everyone", "all", "here", "channel", "group", "server", "relay"].some(word => alias.toLowerCase() === word)) return "alias_reserved";
  return null;
}

export function aliasErrorCode(cause: unknown): AliasErrorCode {
  if (typeof cause === "object" && cause !== null && "code" in cause) {
    const code = (cause as { code?: unknown }).code;
    if (typeof code === "string" && code in ALIAS_ERROR_COPY) return code as AliasErrorCode;
  }
  return "internal";
}
export interface OnboardingState {
  step: OnboardingStep;
  ticket: string;
  alias: string;
  privacyAcknowledged: boolean;
  validation: Record<OnboardingStep, OnboardingValidation>;
  complete: boolean;
  finished: boolean;
}

const initialState: OnboardingState = {
  step: "join-ticket", ticket: "", alias: "", privacyAcknowledged: false,
  validation: { "join-ticket": "unknown", alias: "unknown", privacy: "unknown" }, complete: false, finished: false,
};
let state = initialState;
const listeners = new Set<() => void>();
function emit() { for (const listener of listeners) listener(); }

/** Return the earliest step that has not passed validation, or null when complete. */
export function firstIncompleteStep(value: OnboardingState): OnboardingStep | null {
  return ONBOARDING_STEPS.find(step => value.validation[step] !== "valid") ?? null;
}

/** Resolve any requested step to the earliest step that the user is allowed to visit. */
export function guardOnboardingStep(value: OnboardingState, requested: OnboardingStep): OnboardingStep {
  const requestedIndex = ONBOARDING_STEPS.indexOf(requested);
  const firstIncomplete = firstIncompleteStep(value);
  if (firstIncomplete === null) return requested;
  return ONBOARDING_STEPS.indexOf(firstIncomplete) < requestedIndex ? firstIncomplete : requested;
}

export const onboardingStore = {
  getSnapshot: () => state,
  subscribe(listener: () => void) { listeners.add(listener); return () => listeners.delete(listener); },
  setTicket(ticket: string) { state = { ...state, ticket, validation: { ...state.validation, "join-ticket": "unknown" }, complete: false }; emit(); },
  setAlias(alias: string) { state = { ...state, alias, validation: { ...state.validation, alias: "unknown" }, complete: false }; emit(); },
  acknowledgePrivacy(acknowledged: boolean) {
    state = { ...state, privacyAcknowledged: acknowledged, validation: { ...state.validation, privacy: acknowledged ? "valid" : "unknown" }, complete: false }; emit();
  },
  setValidation(step: OnboardingStep, validation: OnboardingValidation) {
    const next = { ...state, validation: { ...state.validation, [step]: validation } };
    state = { ...next, complete: firstIncompleteStep(next) === null };
    emit();
  },
  /** Invalid forward/deep navigation is redirected to the first incomplete step. */
  navigate(requested: OnboardingStep) {
    state = { ...state, step: guardOnboardingStep(state, requested) };
    emit();
    return state.step;
  },
  finish() {
    if (state.finished) return;
    state = { ...initialState, finished: true };
    emit();
  },
  reset() { state = initialState; emit(); },
};

export function useOnboardingStore<T>(selector: (value: OnboardingState) => T): T {
  return selector(useSyncExternalStore(onboardingStore.subscribe, onboardingStore.getSnapshot, onboardingStore.getSnapshot));
}
