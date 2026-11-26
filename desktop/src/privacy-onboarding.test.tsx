import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { onboardingStore } from "./onboardingStore";
import { PrivacyInformation } from "./privacy-onboarding";

afterEach(() => { cleanup(); onboardingStore.reset(); });

describe("PrivacyInformation", () => {
  it("reports the privacy choice and exits through the shared controller", async () => {
    const onContinue = vi.fn();
    const onExit = vi.fn();
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(true);
    render(<PrivacyInformation onContinue={onContinue} onExit={onExit} />);
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(onboardingStore.getSnapshot().privacyAcknowledged).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await vi.waitFor(() => expect(onExit).toHaveBeenCalledOnce());
    expect(confirm).toHaveBeenCalledOnce();
    expect(onboardingStore.getSnapshot().privacyAcknowledged).toBe(false);
    confirm.mockRestore();
  });

  it("shows the privacy information and advances only on continue", () => {
    const onContinue = vi.fn();
    render(<PrivacyInformation onContinue={onContinue} />);
    expect(screen.getByRole("heading", { name: "Your privacy in Boru" })).toBeTruthy();
    expect(screen.getByText(/does not use a central chat server/)).toBeTruthy();
    expect(screen.getByText(/stores application data locally in SQLite/)).toBeTruthy();
    expect(screen.getByText(/forwards encrypted transport traffic/)).toBeTruthy();
    expect(onContinue).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(onContinue).toHaveBeenCalledOnce();
  });
});
