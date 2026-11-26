import { useSyncExternalStore } from "react";

export const ONBOARDING_STEPS = ["join-ticket", "alias", "privacy"] as const;
export type OnboardingStep = (typeof ONBOARDING_STEPS)[number];
export type OnboardingValidation = "unknown" | "invalid" | "valid";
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
