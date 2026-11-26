import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AliasSetup, normalizeAlias, validateAlias } from "./alias-setup";
import { onboardingStore } from "./onboardingStore";
import { invoke } from "@tauri-apps/api/core";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const mockedInvoke = vi.mocked(invoke);

describe("alias validation", () => {
  it("trims and collapses whitespace before accepting", () => {
    expect(normalizeAlias("  Ada\t Lovelace ")).toBe("Ada Lovelace");
    expect(validateAlias("  Ada\t Lovelace ")).toBeNull();
  });
  it.each([
    ["", "alias_too_short"], ["  ", "alias_too_short"], ["x".repeat(33), "alias_too_long"],
    ["bad@example", "alias_invalid_chars"], ["---", "alias_invalid_chars"], ["ADMIN", "alias_reserved"],
  ] as const)("rejects %j with %s", (value, code) => expect(validateAlias(value)).toBe(code));
  it("accepts unicode and allowed punctuation within length", () => expect(validateAlias("東京-é_7.")).toBeNull());
});

describe("AliasSetup", () => {
  afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.clearAllMocks(); onboardingStore.reset(); });
  beforeEach(() => vi.clearAllMocks());
  it("does not invoke IPC for client-invalid values and shows inline feedback", async () => {
    render(<AliasSetup />);
    fireEvent.change(screen.getByLabelText("Alias"), { target: { value: "admin" } });
    fireEvent.click(screen.getByRole("button", { name: "Save alias" }));
    expect((await screen.findByRole("alert")).textContent).toContain("That alias is reserved");
    expect(mockedInvoke).not.toHaveBeenCalled();
  });
  it("sends the normalized alias and renders success", async () => {
    mockedInvoke.mockResolvedValue("Ada Lovelace");
    render(<AliasSetup />);
    fireEvent.change(screen.getByLabelText("Alias"), { target: { value: "  Ada   Lovelace " } });
    fireEvent.click(screen.getByRole("button", { name: "Save alias" }));
    await waitFor(() => expect(mockedInvoke).toHaveBeenCalledWith("set_alias", { alias: "Ada Lovelace" }));
    expect(await screen.findByText("Alias saved.")).toBeTruthy();
  });
  it("confirms before discarding a non-empty draft and resets only after acceptance", async () => {
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
    const onExit = vi.fn();
    render(<AliasSetup onExit={onExit} />);
    fireEvent.change(screen.getByLabelText("Alias"), { target: { value: "Ada" } });
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(confirm).toHaveBeenCalledOnce());
    expect(onboardingStore.getSnapshot().alias).toBe("Ada");
    expect(onExit).not.toHaveBeenCalled();
    confirm.mockReturnValue(true);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(onExit).toHaveBeenCalledOnce());
    expect(onboardingStore.getSnapshot().alias).toBe("");
    expect(confirm).toHaveBeenCalledTimes(2);
  });
  it("exits an empty alias step without asking for confirmation", async () => {
    const confirm = vi.spyOn(window, "confirm");
    const onExit = vi.fn();
    render(<AliasSetup onExit={onExit} />);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(onExit).toHaveBeenCalledOnce());
    expect(confirm).not.toHaveBeenCalled();
  });
  it("renders only allow-listed backend error copy", async () => {
    mockedInvoke.mockRejectedValue({ code: "alias_taken", message: "sensitive backend detail" });
    render(<AliasSetup />);
    fireEvent.change(screen.getByLabelText("Alias"), { target: { value: "Ada" } });
    fireEvent.click(screen.getByRole("button", { name: "Save alias" }));
    expect((await screen.findByRole("alert")).textContent).toContain("That alias is already in use");
    expect(screen.queryByText("sensitive backend detail")).toBeNull();
  });
});
