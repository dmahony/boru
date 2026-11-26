import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { PrivacyInformation } from "./privacy-onboarding";

describe("PrivacyInformation", () => {
  it("shows the privacy information and advances only on continue", () => {
    const onContinue = vi.fn();
    render(<PrivacyInformation onContinue={onContinue} />);
    expect(screen.getByRole("heading", { name: "Privacy information" })).toBeTruthy();
    expect(screen.getByText(/PROVISIONAL/)).toBeTruthy();
    expect(screen.getByText(/peer-to-peer connections/)).toBeTruthy();
    expect(screen.getByText(/stored locally/)).toBeTruthy();
    expect(screen.getByText(/relay may forward encrypted/)).toBeTruthy();
    expect(onContinue).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(onContinue).toHaveBeenCalledOnce();
  });
});
