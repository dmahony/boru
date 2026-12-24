// @vitest-environment jsdom
import React from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("react-dom/client", () => ({ createRoot: () => ({ render: vi.fn() }) }));
vi.mock("./subscriptions", () => ({ appSubscriptions: { resync: vi.fn() } }));
vi.mock("./media-client", () => ({ MediaTransferError: class extends Error {}, readMediaBlob: vi.fn(), saveMediaDownload: vi.fn(), uploadMedia: vi.fn() }));
vi.mock("./media-benchmark", () => ({ runRealMediaBenchmark: vi.fn() }));
import { ProfileSettings } from "./main";

afterEach(() => { cleanup(); vi.clearAllMocks(); });

describe("ProfileSettings", () => {
  it("saves a changed alias through update_alias and refreshes app state", async () => {
    invoke.mockResolvedValue("Alice Cooper");
    render(<ProfileSettings identity={{ id: "self", display_name: "Alice" }} />);
    fireEvent.change(screen.getByLabelText("Display name"), { target: { value: "Alice Cooper" } });
    fireEvent.click(screen.getByRole("button", { name: "Save profile name" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("update_alias", { displayName: "Alice Cooper" }));
    expect((await screen.findByRole("status")).textContent).toContain("Profile name saved.");
    expect((screen.getByLabelText("Display name") as HTMLInputElement).value).toBe("Alice Cooper");
  });

  it("shows a safe failure message when persistence rejects", async () => {
    invoke.mockRejectedValue(new Error("private backend detail"));
    render(<ProfileSettings identity={{ id: "self", display_name: "Alice" }} />);
    fireEvent.change(screen.getByLabelText("Display name"), { target: { value: "Bob" } });
    fireEvent.click(screen.getByRole("button", { name: "Save profile name" }));
    expect((await screen.findByRole("status")).textContent).toContain("Profile name could not be saved.");
    expect(screen.queryByText("private backend detail")).toBeNull();
  });
});
