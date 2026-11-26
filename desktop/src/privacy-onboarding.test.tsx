import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { onboardingFlow } from "./onboardingFlow";
import { onboardingStore } from "./onboardingStore";
import { PrivacyInformation } from "./privacy-onboarding";

const complete = vi.spyOn(onboardingFlow, "complete");

afterEach(() => {
  cleanup();
  complete.mockReset();
  onboardingStore.reset();
});

describe("PrivacyInformation", () => {
  it("shows privacy information and completes only once on repeated continue triggers", () => {
    render(<PrivacyInformation />);
    expect(screen.getByRole("heading", { name: "Your privacy in Boru" })).toBeTruthy();
    expect(screen.getByText(/does not use a central chat server/)).toBeTruthy();
    expect(screen.getByText(/stores application data locally in SQLite/)).toBeTruthy();
    expect(screen.getByText(/forwards encrypted transport traffic/)).toBeTruthy();
    const button = screen.getByRole("button", { name: "Continue" });
    fireEvent.click(button);
    fireEvent.click(button);
    fireEvent.click(button);
    expect(complete).toHaveBeenCalledOnce();
  });

  it("finishes the onboarding store once and notifies its navigation subscriber once", () => {
    const finished = vi.fn();
    const unsubscribe = onboardingStore.subscribe(() => {
      if (onboardingStore.getSnapshot().finished) finished();
    });
    render(<PrivacyInformation />);
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(onboardingStore.getSnapshot().finished).toBe(true);
    expect(finished).toHaveBeenCalledOnce();
    unsubscribe();
  });

  it("blocks re-entry while the completion callback is in flight", () => {
    let triggerAgain: (() => void) | undefined;
    const onContinue = vi.fn(() => triggerAgain?.());
    render(<PrivacyInformation onContinue={onContinue} />);
    const button = screen.getByRole("button", { name: "Continue" });
    triggerAgain = () => fireEvent.click(button);
    fireEvent.click(button);
    expect(onContinue).toHaveBeenCalledOnce();
    expect(complete).not.toHaveBeenCalled();
  });
});
