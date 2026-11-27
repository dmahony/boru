import { beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
import { PublicLobby } from "./PublicLobby";
const room = { id: "abc", name: "General", topic: "Chat", participant_count: 4, last_activity_at_ms: null };
beforeEach(() => { cleanup(); invoke.mockReset(); invoke.mockResolvedValue([room]); });
describe("PublicLobby", () => {
  it("lists and searches available rooms", async () => {
    render(<PublicLobby onOpen={() => {}} />);
    expect(await screen.findByText("General")).toBeTruthy();
    fireEvent.change(screen.getByPlaceholderText("Search by name or topic"), { target: { value: "unknown" } });
    await waitFor(() => expect(screen.getByText("No rooms match this search.")).toBeTruthy());
  });
  it("shows explicit offline and empty states", async () => {
    invoke.mockRejectedValue(new Error("offline"));
    render(<PublicLobby onOpen={() => {}} />);
    expect(await screen.findByText(/Directory service unavailable/)).toBeTruthy();
    expect(screen.getByText("No cached rooms are available while offline.")).toBeTruthy();
  });
  it("validates and submits a ticket", async () => {
    render(<PublicLobby onOpen={() => {}} />);
    fireEvent.change(screen.getByLabelText("Room ticket"), { target: { value: "short" } });
    fireEvent.click(screen.getByRole("button", { name: "Join room" }));
    expect(await screen.findByText(/Enter a valid room ticket/)).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Room ticket"), { target: { value: "ticket-valid-123" } });
    fireEvent.click(screen.getByRole("button", { name: "Join room" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("join_ticket", { ticket: "ticket-valid-123" }));
    expect(await screen.findByText("Room joined successfully.")).toBeTruthy();
  });
});
