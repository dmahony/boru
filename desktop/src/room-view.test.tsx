// @vitest-environment jsdom
import React from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppSnapshotDto, MessageDto, RoomDto } from "./contract";

const { invoke, resync } = vi.hoisted(() => ({ invoke: vi.fn(), resync: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("react-dom/client", () => ({ createRoot: () => ({ render: vi.fn() }) }));
vi.mock("./subscriptions", () => ({ appSubscriptions: { resync } }));
vi.mock("./media-client", () => ({ MediaTransferError: class extends Error {}, readMediaBlob: vi.fn(), saveMediaDownload: vi.fn(), uploadMedia: vi.fn() }));
vi.mock("./media-benchmark", () => ({ runRealMediaBenchmark: vi.fn() }));

import { RoomView } from "./main";

const room: RoomDto = { id: "001122".padEnd(64, "0"), name: "General", topic: null, participant_count: 2, last_activity_at_ms: null };
const topic = Array.from({ length: 32 }, (_, i) => Number.parseInt(room.id.slice(i * 2, i * 2 + 2), 16));
const message: MessageDto = { id: "m1", conversation_id: room.id, sender_id: "peer", timestamp_ms: 1_700_000_000_000, kind: "text", body: "Welcome", delivery_status: "delivered", attachment_handle: null };
const snapshot = (rooms: RoomDto[] = [room], unread: AppSnapshotDto["unread"] = [{ conversation_id: room.id, count: 3 }]): AppSnapshotDto => ({
  schema_version: 1, identity: { id: "self", display_name: "Me" }, active_profile: null, rooms, direct_messages: [], unread, activity: [], network_health: null, transfers: [],
});

afterEach(() => { cleanup(); vi.clearAllMocks(); });
beforeEach(() => { invoke.mockImplementation(async (command: string) => command === "open_room" ? { messages: [message] } : command === "list_room_members" ? [] : undefined); });

describe("RoomView bridge interactions", () => {
  it("renders room list and snapshot-backed unread count", () => {
    render(<RoomView snapshot={snapshot()} />);
    expect(screen.getByRole("button", { name: /General.*3/ })).toBeTruthy();
    expect(screen.getByText("Choose a room to view its history.")).toBeTruthy();
  });

  it("opens room history, marks it read, and shows persisted delivery state", async () => {
    render(<RoomView snapshot={snapshot()} />);
    fireEvent.click(screen.getByRole("button", { name: /General/ }));
    expect(await screen.findByText("Welcome")).toBeTruthy();
    expect(screen.getByText("delivered")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("open_room", { conversationId: room.id });
    expect(invoke).toHaveBeenCalledWith("mark_read", { request: { conversationId: topic } });
    expect(resync).toHaveBeenCalled();
  });

  it("sends a message through IPC and clears the draft on success", async () => {
    render(<RoomView snapshot={snapshot([room], [])} />);
    fireEvent.click(screen.getByRole("button", { name: /General/ }));
    await screen.findByText("Welcome");
    const input = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(input, { target: { value: "  hello  " } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("send_message", expect.objectContaining({ args: expect.objectContaining({ request: expect.objectContaining({ conversationId: topic, text: "hello", threadTarget: null }) }) })));
    await waitFor(() => expect((input as HTMLInputElement).value).toBe(""));
  });

  it("keeps the draft and displays send failures", async () => {
    invoke.mockImplementation(async (command: string) => { if (command === "open_room") return { messages: [] }; if (command === "send_message") throw new Error("offline"); });
    render(<RoomView snapshot={snapshot()} />);
    fireEvent.click(screen.getByRole("button", { name: /General/ }));
    await screen.findByText("No messages yet. Start the conversation.");
    const input = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(input, { target: { value: "retry me" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect((await screen.findByRole("alert")).textContent).toContain("offline");
    expect((input as HTMLInputElement).value).toBe("retry me");
  });

  it("loads managed members with the exact room topic and refreshes after moderation", async () => {
    const member = { publicKey: "member-key", role: "Member", isBanned: false };
    let finishList!: (rows: typeof member[]) => void;
    let listCalls = 0;
    invoke.mockImplementation(async (command: string) => command === "open_room" ? { messages: [] } : command === "list_room_members" ? (listCalls++ === 0 ? new Promise<typeof member[]>(resolve => { finishList = resolve; }) : [{ ...member, isBanned: true }]) : undefined);
    render(<RoomView snapshot={snapshot()} />);
    fireEvent.click(screen.getByRole("button", { name: /General/ }));
    fireEvent.click(screen.getByText("Members"));
    expect(screen.getByRole("status").textContent).toBe("Loading members…");
    expect(invoke).toHaveBeenCalledWith("list_room_members", { request: { topic } });
    finishList([member]);
    expect(await screen.findByText(/Member/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Ban" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("ban_room_member", { request: { topic: expect.any(Array), member: "member-key" } }));
    await waitFor(() => expect(invoke.mock.calls.filter((call: unknown[]) => call[0] === "list_room_members")).toHaveLength(2));
    expect(screen.getByText(/Banned/)).toBeTruthy();
  });

  it("changes a member role with the supported command and payload", async () => {
    const member = { publicKey: "member-key", role: "Member", isBanned: false };
    invoke.mockImplementation(async (command: string) => command === "open_room" ? { messages: [] } : command === "list_room_members" ? [member] : undefined);
    render(<RoomView snapshot={snapshot()} />);
    fireEvent.click(screen.getByRole("button", { name: /General/ }));
    fireEvent.click(screen.getByText("Members"));
    const role = await screen.findByRole("combobox", { name: "Role for member-key" });
    fireEvent.change(role, { target: { value: "Moderator" } });
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("change_room_member_role", { request: { topic, member: "member-key", role: "Moderator" } }));
    await waitFor(() => expect(invoke.mock.calls.filter((call: unknown[]) => call[0] === "list_room_members")).toHaveLength(2));
  });

  it("disables moderation controls while a command is in flight and shows its error", async () => {
    const member = { publicKey: "member-key", role: "Member", isBanned: false };
    let rejectBan!: (reason: Error) => void;
    invoke.mockImplementation(async (command: string) => {
      if (command === "open_room") return { messages: [] };
      if (command === "list_room_members") return [member];
      if (command === "ban_room_member") return new Promise((_resolve, reject) => { rejectBan = reject; });
    });
    render(<RoomView snapshot={snapshot()} />);
    fireEvent.click(screen.getByRole("button", { name: /General/ }));
    fireEvent.click(screen.getByText("Members"));
    await screen.findByText("member-key");
    fireEvent.click(screen.getByRole("button", { name: "Ban" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Working…" })).toBeTruthy());
    expect(screen.getByRole("combobox", { name: "Role for member-key" }).hasAttribute("disabled")).toBe(true);
    rejectBan(new Error("moderation denied"));
    expect((await screen.findByRole("alert")).textContent).toContain("moderation denied");
    expect(screen.getByRole("button", { name: "Ban" }).hasAttribute("disabled")).toBe(false);
  });

  it("does not expose an unsupported Kick action", async () => {
    invoke.mockImplementation(async (command: string) => command === "open_room" ? { messages: [] } : command === "list_room_members" ? [{ publicKey: "member-key", role: "Member", isBanned: false }] : undefined);
    render(<RoomView snapshot={snapshot()} />);
    fireEvent.click(screen.getByRole("button", { name: /General/ }));
    fireEvent.click(screen.getByText("Members"));
    await screen.findByText("member-key");
    expect(screen.queryByRole("button", { name: /kick/i })).toBeNull();
  });

  it("renders empty, loading, and error states safely", async () => {
    render(<RoomView snapshot={snapshot([])} />);
    expect(screen.getByText("No rooms yet.")).toBeTruthy();
    let finish!: (value: { messages: MessageDto[] }) => void;
    invoke.mockImplementation((command: string) => command === "open_room" ? new Promise(resolve => { finish = resolve; }) : undefined);
    const view = render(<RoomView snapshot={snapshot()} />);
    fireEvent.click(screen.getByRole("button", { name: /General/ }));
    expect(screen.getByText("Loading messages…")).toBeTruthy();
    finish({ messages: [] });
    expect(await screen.findByText("No messages yet. Start the conversation.")).toBeTruthy();
    view.unmount();
    invoke.mockRejectedValue(new Error("history unavailable"));
    render(<RoomView snapshot={snapshot()} />);
    fireEvent.click(screen.getByRole("button", { name: /General/ }));
    expect((await screen.findAllByRole("alert")).some((alert: HTMLElement) => alert.textContent?.includes("history unavailable"))).toBe(true);
  });

  it("restores a per-conversation draft and persists edits", async () => {
    const onPersist = vi.fn();
    render(<RoomView snapshot={snapshot()} drafts={{ [room.id]: "half typed" }} onPersist={onPersist} />);
    fireEvent.click(screen.getByRole("button", { name: /General/ }));
    const input = screen.getByRole("textbox", { name: "Message" }) as HTMLInputElement;
    expect(input.value).toBe("half typed");
    fireEvent.change(input, { target: { value: "half typed more" } });
    await waitFor(() => expect(onPersist).toHaveBeenCalledWith({ drafts: { [room.id]: "half typed more" } }), { timeout: 1000 });
  });

  it("clears the stored draft after a successful send", async () => {
    const onPersist = vi.fn();
    render(<RoomView snapshot={snapshot([room], [])} drafts={{ [room.id]: "hello" }} onPersist={onPersist} />);
    fireEvent.click(screen.getByRole("button", { name: /General/ }));
    await screen.findByText("Welcome");
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(onPersist).toHaveBeenCalledWith({ drafts: {} }));
  });

  it("reopens the remembered conversation on launch without marking it read", async () => {
    render(<RoomView snapshot={snapshot()} initialConversationId={room.id} />);
    expect(await screen.findByText("Welcome")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("open_room", { conversationId: room.id });
    expect(invoke).not.toHaveBeenCalledWith("mark_read", expect.anything());
  });
});
