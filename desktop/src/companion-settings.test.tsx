import React from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
import { CompanionSettings } from "./companion-settings";
afterEach(cleanup);
beforeEach(() => invoke.mockReset());
const invitation = { invitation: "real-encoded-invite", expiresAtMs: 1900000000000 };
const claim = { invitationId: "aabb", deviceKey: "key", deviceName: "Phone", comparisonCode: "123456", status: "pending" };
const device = { registrationId: "reg-1", deviceId: "device-1", grantRevision: 2, revoked: false };
function defaults() {
  invoke.mockImplementation(async (command: string) => {
    if (command === "companion_list_claims") return [claim];
    if (command === "list_companion_devices") return [device];
    if (command === "create_companion_invitation") return invitation;
    return { changed: true };
  });
}
describe("CompanionSettings", () => {
  it("renders invite returned by the real command", async () => {
    defaults(); render(<CompanionSettings />);
    fireEvent.click(screen.getByRole("button", { name: "Create pairing invite" }));
    expect((await screen.findByLabelText("Pairing invitation") as HTMLTextAreaElement).value).toBe("real-encoded-invite");
    expect(invoke).toHaveBeenCalledWith("create_companion_invitation", { request: { routingHints: [] } });
  });
  it("renders comparison code and calls approve", async () => {
    defaults(); render(<CompanionSettings />);
    expect(await screen.findByText("123456")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Approve" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("approve_companion_claim", { request: { invitationId: "aabb" } }));
  });
  it("renders linked device returned by command", async () => {
    defaults(); render(<CompanionSettings />);
    expect(await screen.findByText("device-1")).toBeTruthy();
    expect(screen.getByText("Grant revision 2")).toBeTruthy();
  });
  it("wires revoke and refreshes the list without restart", async () => {
    defaults(); render(<CompanionSettings />);
    fireEvent.click(await screen.findByRole("button", { name: "Revoke" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("revoke_companion_device", { registrationId: "reg-1" }));
    await waitFor(() => expect(invoke.mock.calls.filter(([name]) => name === "list_companion_devices").length).toBeGreaterThan(1));
  });
});
