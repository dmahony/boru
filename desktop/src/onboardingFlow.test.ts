import { afterEach, describe, expect, it, vi } from "vitest";
import { cancelOnboarding, completeOnboarding } from "./onboardingFlow";
import { onboardingStore } from "./onboardingStore";

afterEach(() => onboardingStore.reset());

describe("shared onboarding lifecycle", () => {
  it("finishes once and clears transient draft state", () => {
    onboardingStore.setTicket("secret-ticket");
    const destination = vi.fn();
    let transitions = 0;
    const unsubscribe = onboardingStore.subscribe(() => {
      if (onboardingStore.getSnapshot().finished) transitions += 1;
    });
    expect(completeOnboarding()).toBe(true);
    expect(completeOnboarding()).toBe(false);
    unsubscribe();
    destination();
    expect(transitions).toBe(1);
    expect(destination).toHaveBeenCalledTimes(1);
    expect(onboardingStore.getSnapshot()).toMatchObject({ finished: true, ticket: "", alias: "", privacyAcknowledged: false, step: "join-ticket" });
  });

  it("asks once before discarding entered data and resets on confirmation", async () => {
    onboardingStore.setAlias("draft");
    const confirm = vi.fn().mockResolvedValue(false);
    const exit = vi.fn();
    expect(await cancelOnboarding(confirm, exit)).toBe(false);
    expect(confirm).toHaveBeenCalledOnce();
    expect(exit).not.toHaveBeenCalled();
    expect(onboardingStore.getSnapshot().alias).toBe("draft");
    confirm.mockResolvedValue(true);
    expect(await cancelOnboarding(confirm, exit)).toBe(true);
    expect(confirm).toHaveBeenCalledTimes(2);
    expect(exit).toHaveBeenCalledOnce();
    expect(onboardingStore.getSnapshot()).toMatchObject({ finished: false, alias: "", ticket: "", privacyAcknowledged: false, step: "join-ticket" });
  });

  it("exits an empty flow immediately without confirmation", async () => {
    const confirm = vi.fn();
    const exit = vi.fn();
    expect(await cancelOnboarding(confirm, exit)).toBe(true);
    expect(confirm).not.toHaveBeenCalled();
    expect(exit).toHaveBeenCalledOnce();
  });
});
