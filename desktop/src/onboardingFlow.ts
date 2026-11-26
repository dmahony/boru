import { onboardingStore } from "./onboardingStore";

let completionInProgress = false;

/** Complete once; IdentityGate observes `finished` and activates WorkspaceApp. */
export function completeOnboarding(): boolean {
  if (completionInProgress || onboardingStore.getSnapshot().finished) return false;
  completionInProgress = true;
  try {
    onboardingStore.finish();
    return true;
  } finally {
    completionInProgress = false;
  }
}

/** Shared exit controller. Confirmation is requested only for a non-empty draft. */
export async function cancelOnboarding(
  confirmDiscard: () => boolean | Promise<boolean>,
  onExit: () => void,
): Promise<boolean> {
  const state = onboardingStore.getSnapshot();
  const hasData = state.ticket.trim() !== "" || state.alias.trim() !== "" || state.privacyAcknowledged || state.step !== "join-ticket";
  if (hasData && !(await confirmDiscard())) return false;
  onboardingStore.reset();
  onExit();
  return true;
}

/** Call from all three step components; they share this same lifecycle API. */
export const onboardingFlow = { complete: completeOnboarding, cancel: cancelOnboarding };
