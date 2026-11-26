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
});
