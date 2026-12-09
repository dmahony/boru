import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { ContactsPanel } from "./ContactsPanel";

const { invoke, listen } = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen }));

const contact = { id: "peer-a", display_name: "Alice", status: "accepted" as const };
afterEach(() => cleanup());
beforeEach(() => {
  vi.clearAllMocks();
  listen.mockResolvedValue(() => {});
  invoke.mockImplementation((command: string) => {
    if (command === "get_contacts") return Promise.resolve([contact]);
    if (command === "list_friend_requests" || command === "list_peer_projections") return Promise.resolve([]);
    if (command === "get_peer_profile") return Promise.resolve({ peerId: "peer-a", relationship: "friends", projection: null });
    if (command === "start_direct_message") return Promise.resolve("topic-a");
    return Promise.resolve("ok");
  });
});

describe("ContactsPanel", () => {
  it("renders friends and delegates direct-message start to the authorized Rust command", async () => {
    const onStartDm = vi.fn();
    render(<ContactsPanel ownProfile={{ id: "local", display_name: "Me", description: "Hello" }} onStartDm={onStartDm} />);
    expect(await screen.findByText("Alice")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Message" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("start_direct_message", { request: { peerId: "peer-a" } }));
    await waitFor(() => expect(onStartDm).toHaveBeenCalledWith("topic-a"));
  });

  it("shows the local profile and discovery empty state", async () => {
    render(<ContactsPanel ownProfile={{ id: "local", display_name: "Me", description: "Hello" }} onStartDm={() => {}} />);
    fireEvent.click(await screen.findByRole("button", { name: "Discover (0)" }));
    expect(await screen.findByText(/No peers discovered yet/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "My profile" }));
    expect(await screen.findByText("Hello")).toBeTruthy();
  });
});
