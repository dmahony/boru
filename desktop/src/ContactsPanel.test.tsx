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

  it("sends a friend request and renders the outgoing pending state", async () => {
    const requests: Array<{ requestId: string; peerId: string; direction: "incoming" | "outgoing"; message: string | null; createdAtUnixMs: number }> = [];
    invoke.mockImplementation((command: string, payload?: { args?: { peerId?: string } }) => {
      if (command === "get_contacts") return Promise.resolve([]);
      if (command === "list_friend_requests") return Promise.resolve([...requests]);
      if (command === "list_peer_projections") return Promise.resolve([]);
      if (command === "friend_request") {
        requests.push({ requestId: "out-1", peerId: payload?.args?.peerId ?? "", direction: "outgoing", message: null, createdAtUnixMs: 1 });
        return Promise.resolve("out-1");
      }
      return Promise.resolve("ok");
    });
    render(<ContactsPanel ownProfile={null} onStartDm={() => {}} />);
    const input = await screen.findByRole("textbox", { name: "Peer public key" });
    fireEvent.change(input, { target: { value: "peer-b" } });
    fireEvent.click(screen.getByRole("button", { name: "Send request" }));
    expect(await screen.findByText("peer-b")).toBeTruthy();
    expect(await screen.findByText("Awaiting response")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("friend_request", { args: { peerId: "peer-b", message: null } });
  });

  it.each([
    ["Accept", "accept_friend_request", "accepted"],
    ["Decline", "decline_friend_request", "declined"],
  ])("applies the incoming request %s lifecycle action", async (label, command, result) => {
    let pending = true;
    const requests = [{ requestId: "in-1", peerId: "peer-c", direction: "incoming", message: "hello", createdAtUnixMs: 1 }];
    invoke.mockImplementation((name: string) => {
      if (name === "get_contacts") return Promise.resolve(result === "accepted" && !pending ? [{ id: "peer-c", display_name: "Carol", status: "accepted" }] : []);
      if (name === "list_friend_requests") return Promise.resolve(pending ? requests : []);
      if (name === "list_peer_projections") return Promise.resolve([]);
      if (name === command) { pending = false; return Promise.resolve(result); }
      return Promise.resolve("ok");
    });
    render(<ContactsPanel ownProfile={null} onStartDm={() => {}} />);
    expect(await screen.findByText("peer-c")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: label }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith(command, { args: { requestId: "in-1" } }));
    await waitFor(() => expect(screen.queryByRole("button", { name: label })).toBeNull());
    if (result === "accepted") expect(await screen.findByText("Friend")).toBeTruthy();
    else expect(await screen.findByText("No friends yet. Discover peers or send a request.")).toBeTruthy();
  });
});
