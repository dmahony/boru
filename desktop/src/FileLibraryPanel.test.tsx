// @vitest-environment jsdom
import React from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { FileLibraryPanel } from "./FileLibraryPanel";

const libraryItem = {
  id: "library-id",
  displayName: "report.pdf",
  description: "Quarterly report",
  contentHash: "a".repeat(64),
  sizeBytes: 128,
  mimeType: "application/pdf",
  storageMode: "reference" as const,
  sourcePath: "/local/report.pdf",
};
const offer = {
  contentHash: "b".repeat(64),
  profileUserId: "owner",
  metadataId: "offer-metadata",
  displayFilename: "shared.pdf",
  description: "Shared copy",
  offered: true,
  createdAtMs: 10,
  updatedAtMs: 20,
  version: 1,
};
const offerDetail = {
  contentHash: offer.contentHash,
  metadataId: offer.metadataId,
  displayFilename: offer.displayFilename,
  description: offer.description,
  offered: offer.offered,
  size: 128,
  mimeType: "application/pdf",
  referenced: true,
};

beforeEach(() => {
  invoke.mockImplementation(async (command: string) => {
    if (command === "file_library_catalogue") return [libraryItem];
    if (command === "file_library_detail") return libraryItem;
    if (command === "file_library_shared_offers") return [offer];
    if (command === "file_library_local_permissions") return [];
    if (command === "file_offer_get") return offerDetail;
    if (command === "get_app_snapshot") return { rooms: [] };
    return undefined;
  });
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("FileLibraryPanel", () => {
  it("uses the source-backed filter and the correct detail IPC for library items and offers", async () => {
    render(<FileLibraryPanel />);

    fireEvent.click(await screen.findByRole("button", { name: "Show details for report.pdf" }));
    expect(await screen.findByText("File details: report.pdf")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("file_library_detail", { id: "library-id" });

    fireEvent.click(screen.getByRole("button", { name: "Show offer details for shared.pdf" }));
    expect(await screen.findByText("Shared offer: shared.pdf")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("file_offer_get", { contentHash: offer.contentHash });

    fireEvent.change(screen.getByRole("textbox", { name: "Filter files" }), { target: { value: "report" } });
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("file_library_catalogue", {
        request: { filter: "report", offset: 0, limit: 200 },
      });
    });
  });
});
