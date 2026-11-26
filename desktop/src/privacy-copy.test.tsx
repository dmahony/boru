import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
import { IdentityGate } from "./main";
import { PrivacyInformation } from "./privacy-onboarding";

describe("privacy copy consistency", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue({ state: "no_identity" }));
  it("renders identical shared copy in IdentityGate and onboarding", async () => {
    render(<><IdentityGate /><PrivacyInformation /></>);
    fireEvent.click(await screen.findByRole("button", { name: "Privacy information" }));
    await waitFor(() => expect(document.querySelectorAll(".privacy-onboarding")).toHaveLength(2));
    const rendered = document.querySelectorAll(".privacy-onboarding");
    expect(rendered[0].textContent).toBe(rendered[1].textContent);
  });
});
