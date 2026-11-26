import { afterEach, describe, expect, it } from "vitest";
import { firstIncompleteStep, guardOnboardingStep, onboardingStore, ONBOARDING_STEPS } from "./onboardingStore";

afterEach(() => onboardingStore.reset());

describe("onboardingStore routing", () => {
  it("defines the flow once and starts at the first step", () => {
    expect(ONBOARDING_STEPS).toEqual(["join-ticket", "alias", "privacy"]);
    expect(firstIncompleteStep(onboardingStore.getSnapshot())).toBe("join-ticket");
  });

  it("redirects a deep link to the earliest incomplete step", () => {
    onboardingStore.setValidation("join-ticket", "valid");
    expect(guardOnboardingStep(onboardingStore.getSnapshot(), "privacy")).toBe("alias");
    onboardingStore.setValidation("alias", "valid");
    expect(guardOnboardingStep(onboardingStore.getSnapshot(), "privacy")).toBe("privacy");
  });

  it("allows backward navigation and marks completion only when every step is valid", () => {
    onboardingStore.setValidation("join-ticket", "valid");
    onboardingStore.setValidation("alias", "valid");
    onboardingStore.setValidation("privacy", "valid");
    expect(onboardingStore.getSnapshot().complete).toBe(true);
    expect(onboardingStore.navigate("join-ticket")).toBe("join-ticket");
    onboardingStore.setValidation("alias", "invalid");
    expect(onboardingStore.getSnapshot().complete).toBe(false);
  });
});
