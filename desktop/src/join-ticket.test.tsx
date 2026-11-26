import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { joinTicketErrorMessage, JOIN_TICKET_COPY, validateJoinTicket } from "./join-ticket";
import { onboardingStore } from "./onboardingStore";

const { invoke, resync } = vi.hoisted(() => ({ invoke: vi.fn(), resync: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("react-dom/client", () => ({ createRoot: () => ({ render: () => {} }) }));
vi.mock("./subscriptions", () => ({ appSubscriptions: { resync, subscribe: vi.fn() } }));
import { JoinTicketForm } from "./main";

describe("join ticket", () => {
  afterEach(() => { cleanup(); onboardingStore.reset(); vi.restoreAllMocks(); });
  it("trims outer whitespace and rejects empty input without IPC", () => {
    expect(validateJoinTicket("  ticket  ")).toEqual({ ticket: "ticket" });
    expect(validateJoinTicket(" \n ")).toEqual({ error: JOIN_TICKET_COPY.empty });
  });
  it("maps only stable backend codes and never renders rejection details", () => {
    expect(joinTicketErrorMessage({ code: "invalid_ticket", message: "private detail" })).toBe(JOIN_TICKET_COPY.invalid);
    expect(joinTicketErrorMessage("secret key: abc")).toBe(JOIN_TICKET_COPY.internal);
    expect(joinTicketErrorMessage({ code: "ticket_unreachable" })).toBe(JOIN_TICKET_COPY.unreachable);
  });
  it("shows inline empty-input error without invoking the backend", () => {
    invoke.mockReset();
    render(<JoinTicketForm />);
    fireEvent.click(screen.getByRole("button", { name: "Join room" }));
    expect(screen.getByRole("alert").textContent).toBe(JOIN_TICKET_COPY.empty);
    expect(invoke).not.toHaveBeenCalled();
  });
  it("asks the shared confirmation before discarding an entered ticket", async () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
    const onExit = vi.fn();
    render(<JoinTicketForm onExit={onExit} />);
    fireEvent.change(screen.getByLabelText("Room ticket"), { target: { value: "draft-ticket" } });
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await vi.waitFor(() => expect(confirm).toHaveBeenCalledOnce());
    expect(onboardingStore.getSnapshot().ticket).toBe("draft-ticket");
    expect(onExit).not.toHaveBeenCalled();
    confirm.mockReturnValue(true);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await vi.waitFor(() => expect(onExit).toHaveBeenCalledOnce());
    expect(onboardingStore.getSnapshot().ticket).toBe("");
    expect(confirm).toHaveBeenCalledTimes(2);
  });
  it("exits an empty ticket step without confirmation", async () => {
    const confirm = vi.spyOn(window, "confirm");
    const onExit = vi.fn();
    render(<JoinTicketForm onExit={onExit} />);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await vi.waitFor(() => expect(onExit).toHaveBeenCalledOnce());
    expect(confirm).not.toHaveBeenCalled();
  });
  it("submits the trimmed ticket and shows a safe error", async () => {
    invoke.mockReset().mockRejectedValue({ code: "invalid_ticket", message: "private ticket details" });
    render(<JoinTicketForm />);
    fireEvent.change(screen.getByLabelText("Room ticket"), { target: { value: "  synthetic-ticket  " } });
    fireEvent.click(screen.getByRole("button", { name: "Join room" }));
    expect((await screen.findByRole("alert")).textContent).toBe(JOIN_TICKET_COPY.invalid);
    expect(screen.getByRole("alert").textContent).not.toContain("private ticket details");
    expect(invoke).toHaveBeenCalledWith("join_ticket", { ticket: "synthetic-ticket" });
  });
});
