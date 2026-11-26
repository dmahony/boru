import React from "react";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
import { TunnelManager } from "./tunnel-manager";

afterEach(() => cleanup());
beforeEach(() => invoke.mockReset());

const tunnels = [{
  id: "tunnel-1", target: "127.0.0.1:8080", status: "active" as const,
  allowedPeer: "peer-1234567890abcdef", expiresAtMs: 1_893_456_000_000, activeConnections: 3,
}];

describe("TunnelManager", () => {
  it("renders tunnel details from the typed list response", async () => {
    invoke.mockImplementation(async (command: string) => command === "tunnel_list" ? tunnels : []);
    render(<TunnelManager />);
    expect(await screen.findByText("127.0.0.1:8080")).toBeTruthy();
    expect(screen.getByText("Status: active")).toBeTruthy();
    expect(screen.getByText("peer-123…abcdef")).toBeTruthy();
    expect(screen.getByText(/Expires:/)).toBeTruthy();
    expect(screen.getByText("Active connections: 3")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("tunnel_list");
  });

  it("revokes the selected tunnel and refreshes to its revoked state", async () => {
    let revoked = false;
    invoke.mockImplementation(async (command: string, args?: { tunnelId: string }) => {
      if (command === "tunnel_list") return [{ ...tunnels[0], status: revoked ? "revoked" : "active" }];
      if (command === "revoke_tunnel") { revoked = true; expect(args).toEqual({ tunnelId: "tunnel-1" }); return undefined; }
      return [];
    });
    render(<TunnelManager />);
    const button = await screen.findByRole("button", { name: "Revoke tunnel to 127.0.0.1:8080" });
    await userEvent.setup().click(button);
    expect(await screen.findByText("Revoked")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("revoke_tunnel", { tunnelId: "tunnel-1" });
    await waitFor(() => expect(invoke.mock.calls.filter(([command]) => command === "tunnel_list")).toHaveLength(2));
  });

  it("shows readable IPC errors and a share prompt for an empty list", async () => {
    let shouldFail = true;
    invoke.mockImplementation(async (command: string) => {
      if (command !== "tunnel_list") return [];
      if (shouldFail) throw "runtime_unavailable";
      return [];
    });
    const { rerender } = render(<TunnelManager />);
    expect(await screen.findByText("The tunnel service is unavailable. Try again shortly.")).toBeTruthy();
    shouldFail = false;
    rerender(<TunnelManager />);
    await userEvent.setup().click(await screen.findByRole("button", { name: "Try again" }));
    expect(await screen.findByText(/No shared tunnels yet/)).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "Share a tunnel" }).length).toBeGreaterThan(0);
  });

  it("shows a safe untrusted-peer rejection when revocation is rejected", async () => {
    invoke.mockImplementation(async (command: string) => {
      if (command === "tunnel_list") return tunnels;
      if (command === "revoke_tunnel") throw "untrusted_peer";
      return [];
    });
    render(<TunnelManager />);
    const user = userEvent.setup();
    const revoke = await screen.findByRole("button", { name: "Revoke tunnel to 127.0.0.1:8080" });
    revoke.focus();
    await user.keyboard("{Enter}");
    expect((await screen.findByRole("alert")).textContent).toContain("This contact is no longer trusted. Choose a trusted contact and try again.");
  });

  it("opens sharing from the keyboard and exposes labeled controls", async () => {
    invoke.mockImplementation(async (command: string) => command === "tunnel_list" ? [] : []);
    render(<TunnelManager />);
    const user = userEvent.setup();
    const share = await screen.findByRole("button", { name: "Share a tunnel" });
    share.focus();
    await user.keyboard(" ");
    expect(await screen.findByRole("dialog", { name: "Create and share a tunnel" })).toBeTruthy();
    expect(screen.getByText(/No local TCP services were found/)).toBeTruthy();
    expect(screen.getByLabelText("Find trusted contact")).toBeTruthy();
  });
});
