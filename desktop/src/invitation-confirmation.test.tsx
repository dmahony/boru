import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { invoke, listen } = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen }));
vi.mock("react-dom/client", () => ({ createRoot: () => ({ render: () => {} }) }));
vi.mock("./subscriptions", () => ({ appSubscriptions: { subscribe: () => () => {}, resync: vi.fn() } }));

import { App } from "./main";

const safeInvitation = { id: "opaque-stage-id", roomId: "room-public-id", owner: "owner-public-id" };
let staged!: (event: { payload: unknown }) => void;
let unlisten: ReturnType<typeof vi.fn>;

beforeEach(() => {
  invoke.mockReset();
  listen.mockReset();
  unlisten = vi.fn();
  listen.mockImplementation(async (_name: string, callback: typeof staged) => { staged = callback; return unlisten; });
  invoke.mockImplementation(async (command: string) => {
    if (command === "get_startup_state") return { state: "selected", endpointId: "endpoint-public-id" };
    if (command === "list_staged_room_invitations") return [];
    if (command === "get_settings") return { preferences: {} };
    if (command === "get_ui_preferences") return {};
    if (command === "get_snapshot") return { snapshot: { schema_version: 1, identity: { id: "endpoint-public-id" }, rooms: [], unread: [] }, cursor: { epoch: "e", revision: 0 } };
    return undefined;
  });
});
afterEach(() => cleanup());

async function launch() {
  render(<App />);
  await screen.findByRole("navigation", { name: "Main navigation" });
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("list_staged_room_invitations"));
}

function deliver(item = safeInvitation) {
  act(() => staged({ payload: item }));
}

describe("room invitation confirmation delivery", () => {
  it("renders only safe staged metadata and recovers a cold-start staged event", async () => {
    invoke.mockImplementation(async (command: string) => {
      if (command === "get_startup_state") return { state: "selected", endpointId: "endpoint-public-id" };
      if (command === "list_staged_room_invitations") return [safeInvitation];
      if (command === "get_settings") return { preferences: {} };
      if (command === "get_ui_preferences") return {};
      return undefined;
    });
    await launch();
    expect(await screen.findByRole("dialog", { name: "Join this room?" })).toBeTruthy();
    expect(screen.getByText("room-public-id")).toBeTruthy();
    expect(screen.getByText("owner-public-id")).toBeTruthy();
    expect(document.body.textContent).not.toContain("ticket");
    expect(document.body.textContent).not.toContain("secret");
  });

  it("deduplicates staged event IDs and accepts through one-shot command", async () => {
    await launch();
    deliver();
    deliver();
    expect(screen.getAllByRole("dialog")).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Accept invitation" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("accept_room_invitation", { id: safeInvitation.id }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(invoke.mock.calls.filter(([command]) => command === "accept_room_invitation")).toHaveLength(1);
  });

  it("shows a safe accept error without exposing backend error details", async () => {
    await launch();
    deliver();
    invoke.mockImplementation(async (command: string) => {
      if (command === "accept_room_invitation") throw new Error("ticket=discovery-secret");
      return undefined;
    });
    fireEvent.click(screen.getByRole("button", { name: "Accept invitation" }));
    expect(await screen.findByRole("alert")).toHaveProperty("textContent", "Boru couldn't accept this invitation. It can no longer be used.");
    expect(document.body.textContent).not.toContain("discovery-secret");
  });

  it("cancels by consuming staging only and unregisters its event listener on unmount", async () => {
    const { unmount } = render(<App />);
    await screen.findByRole("navigation", { name: "Main navigation" });
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("list_staged_room_invitations"));
    deliver();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("cancel_room_invitation", { id: safeInvitation.id }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(invoke).not.toHaveBeenCalledWith("accept_room_invitation", expect.anything());
    expect(invoke).not.toHaveBeenCalledWith("authorize_room", expect.anything());
    unmount();
    expect(unlisten).toHaveBeenCalledOnce();
  });
});
