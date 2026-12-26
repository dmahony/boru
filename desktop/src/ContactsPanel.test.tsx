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

  it("uses validated invitation acceptance and distinguishes saved requests from transport delivery failures", async () => {
    invoke.mockImplementation((command: string) => {
      if (command === "get_contacts" || command === "list_friend_requests" || command === "list_peer_projections") return Promise.resolve([]);
      if (command === "get_peer_profile") return Promise.resolve({ peerId: "peer-invite", relationship: "not_friend", projection: null });
      if (command === "accept_invitation") return Promise.resolve({ peerId: "peer-invite", requestId: "request-1", outcome: "requestSent", persisted: true, delivery: "failed", transportError: "whisper unavailable" });
      return Promise.resolve("ok");
    });
    render(<ContactsPanel ownProfile={null} onStartDm={() => {}} />);
    fireEvent.change(await screen.findByLabelText("Peer invitation"), { target: { value: "boru-chat://pair/encoded-ticket" } });
    fireEvent.click(screen.getByRole("button", { name: "Accept invitation" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("accept_invitation", { args: { invitation: "boru-chat://pair/encoded-ticket" } }));
    expect(invoke).not.toHaveBeenCalledWith("friend_request", expect.anything());
    expect((await screen.findByRole("status")).textContent).toContain("Invitation saved for peer-invite; transport delivery failed: whisper unavailable");
    fireEvent.click(screen.getByRole("button", { name: "View peer relationship" }));
    expect(await screen.findByText("Relationship: not_friend")).toBeTruthy();
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("get_peer_profile", { request: { peerId: "peer-invite" } }));
  });

  it("reports invitation persistence failures as errors rather than delivery failures", async () => {
    invoke.mockImplementation((command: string) => {
      if (command === "get_contacts" || command === "list_friend_requests" || command === "list_peer_projections") return Promise.resolve([]);
      if (command === "accept_invitation") return Promise.reject("INVALID_PARAM: invitation");
      return Promise.resolve("ok");
    });
    render(<ContactsPanel ownProfile={null} onStartDm={() => {}} />);
    fireEvent.change(await screen.findByLabelText("Peer invitation"), { target: { value: "invalid" } });
    fireEvent.click(screen.getByRole("button", { name: "Accept invitation" }));
    expect((await screen.findByRole("alert")).textContent).toContain("Invitation was not accepted or saved: INVALID_PARAM: invitation");
  });

  it("drives accept, decline, block, and rejects JS attempts to bypass blocked-peer policy", async () => {
    const acceptedRequest = { requestId: "accept-1", peerId: "peer-in", direction: "incoming", message: null, createdAtUnixMs: 1 };
    const declinedRequest = { requestId: "decline-1", peerId: "peer-out", direction: "incoming", message: null, createdAtUnixMs: 2 };
    let friends = [contact];
    let requests = [acceptedRequest, declinedRequest];
    let blocked = false;
    invoke.mockImplementation((command: string, payload?: { args?: { peerId?: string; requestId?: string } }) => {
      if (command === "get_contacts") return Promise.resolve(friends);
      if (command === "list_friend_requests") return Promise.resolve(requests);
      if (command === "list_peer_projections") return Promise.resolve([]);
      if (command === "get_peer_profile") return Promise.resolve({ peerId: "peer-in", relationship: "friends", projection: null });
      if (command === "accept_friend_request") {
        requests = requests.filter(r => r.requestId !== payload?.args?.requestId);
        friends = [...friends, { id: "peer-in", display_name: "Incoming", status: "accepted" as const }];
        return Promise.resolve({ requestId: "accept-1", peerId: "peer-in", persisted: true, delivery: "sent", transportError: null });
      }
      if (command === "decline_friend_request") {
        requests = requests.filter(r => r.requestId !== payload?.args?.requestId);
        return Promise.resolve({ requestId: "decline-1", peerId: "peer-decline", persisted: true, delivery: "sent", transportError: null });
      }
      if (command === "block_friend") { blocked = true; friends = friends.filter(c => c.id !== payload?.args?.peerId); }
      if (command === "accept_invitation" && blocked) return Promise.reject("BLOCKED_PEER");
      return Promise.resolve("ok");
    });
    render(<ContactsPanel ownProfile={null} onStartDm={() => {}} />);
    expect(await screen.findByText("peer-in")).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "Accept" })[0]);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("accept_friend_request", { args: { requestId: "accept-1" } }));
    expect(await screen.findByText("Relationship: friends")).toBeTruthy();
    expect(screen.getByText("Friend request accepted and sent to peer-in.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Friends/ }));
    await waitFor(() => expect(screen.getByText("Incoming")).toBeTruthy());
    fireEvent.click(screen.getByRole("button", { name: "Decline" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("decline_friend_request", { args: { requestId: "decline-1" } }));
    expect(await screen.findByText("Friend request declined and sent to peer-decline.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Friends/ }));
    fireEvent.click(screen.getAllByRole("button", { name: "Block" })[0]);
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("block_friend", { args: { peerId: "peer-a", message: null } }));
    fireEvent.change(screen.getByLabelText("Peer invitation"), { target: { value: "peer-a" } });
    fireEvent.click(screen.getByRole("button", { name: "Accept invitation" }));
    expect((await screen.findByRole("alert")).textContent).toContain("BLOCKED_PEER");
    expect(invoke).toHaveBeenCalledWith("accept_invitation", { args: { invitation: "peer-a" } });
    expect(blocked).toBe(true);
  });

  it("creates a runtime-owned invitation through Tauri and displays the returned URI", async () => {
    invoke.mockImplementation((command: string) => {
      if (command === "get_contacts" || command === "list_friend_requests" || command === "list_peer_projections") return Promise.resolve([]);
      if (command === "create_peer_invitation") return Promise.resolve("boru-chat://pair/fresh-runtime-invite");
      return Promise.resolve("ok");
    });
    render(<ContactsPanel ownProfile={{ id: "local", display_name: "Me", description: null }} onStartDm={() => {}} />);
    fireEvent.click(await screen.findByRole("button", { name: "My profile" }));
    fireEvent.click(screen.getByRole("button", { name: "Create invitation" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("create_peer_invitation"));
    expect((await screen.findByLabelText("Generated peer invitation")).getAttribute("value"))
      .toBe("boru-chat://pair/fresh-runtime-invite");
  });

  it("saves own profile display name via the authorized Tauri command", async () => {
    render(<ContactsPanel ownProfile={{ id: "local", display_name: "Me", description: "Hello" }} onStartDm={() => {}} />);
    fireEvent.click(await screen.findByRole("button", { name: "My profile" }));
    fireEvent.change(screen.getByLabelText("Profile display name"), { target: { value: "Updated name" } });
    fireEvent.click(screen.getByRole("button", { name: "Save profile" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("update_alias", { displayName: "Updated name" }));
    expect((await screen.findByRole("status")).textContent).toBe("Profile saved.");
  });

  it("shows the local profile and discovery empty state", async () => {
    render(<ContactsPanel ownProfile={{ id: "local", display_name: "Me", description: "Hello" }} onStartDm={() => {}} />);
    fireEvent.click(await screen.findByRole("button", { name: "Discover (0)" }));
    expect(await screen.findByText(/No peers discovered yet/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "My profile" }));
    expect(await screen.findByText("Hello")).toBeTruthy();
  });
});
