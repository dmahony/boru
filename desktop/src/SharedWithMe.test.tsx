import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { SharedWithMe } from "./SharedWithMe";
import type { FileDownload } from "./download-queue";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

const friend = { peerId: "peer-a", label: "Ari" };
const otherFriend = { peerId: "peer-b", label: "Bea" };
const file = {
  shared_file_id: "f1",
  display_name: "../../<img src=x onerror=alert(1)>",
  description: null,
  mime_type: "text/plain",
  size_bytes: 12,
  content_hash: "abc",
  version_number: 1,
  updated_at_ms: 1,
  collection_ids: [],
  children: [],
};
const persisted: FileDownload = {
  id: 2,
  contentHash: "abc",
  remotePeer: "peer-a",
  state: "queued",
  bytesDownloaded: 0,
  totalBytes: 12,
  lastError: null,
  retryCount: 0,
};
let eventListener: ((event: { payload: unknown }) => void) | undefined;
let queue: FileDownload[] = [];
let queueListAttempts = 0;

describe("SharedWithMe", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    eventListener = undefined;
    queue = [persisted];
    queueListAttempts = 0;
    vi.mocked(listen).mockImplementation(async (_name, callback) => {
      eventListener = callback as typeof eventListener;
      return vi.fn();
    });
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === "list_catalogue_friends") return [friend] as never;
      if (command === "fetch_friend_catalogue") return [file] as never;
      if (command === "list_file_downloads") return queue as never;
      if (command === "queue_file_download")
        return {
          ...persisted,
          id: 3,
          remotePeer: (args as { peerId: string }).peerId,
        } as never;
      if (command === "cancel_file_download")
        return { ...persisted, state: "cancelled" } as never;
      if (command === "retry_file_download")
        return { ...persisted, state: "queued", lastError: null } as never;
      return undefined as never;
    });
  });
  afterEach(cleanup);

  it("selects an accepted friend, browses, and starts the selected catalogue item", async () => {
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === "list_catalogue_friends")
        return [friend, otherFriend] as never;
      if (command === "fetch_friend_catalogue") return [file] as never;
      if (command === "list_file_downloads") return [] as never;
      if (command === "queue_file_download")
        return {
          ...persisted,
          remotePeer: (args as { peerId: string }).peerId,
        } as never;
      return undefined as never;
    });
    render(<SharedWithMe />);
    await screen.findByRole("option", { name: "Ari" });
    fireEvent.change(screen.getByRole("combobox", { name: "Friend" }), {
      target: { value: "peer-b" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Browse / refresh" }));
    expect(await screen.findByText(file.display_name)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Download" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("queue_file_download", {
        file,
        peerId: "peer-b",
      }),
    );
    expect(invoke).toHaveBeenCalledWith("fetch_friend_catalogue", {
      peerId: "peer-b",
    });
  });

  it("loads persisted queue state and renders progress, cancel/retry, completion and failure safely", async () => {
    render(<SharedWithMe />);
    expect(await screen.findByText(/queued/)).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("list_file_downloads");
    expect(
      await screen.findByText(file.display_name).catch(() => null),
    ).toBeNull();
    queue = [{ ...persisted, state: "downloading", bytesDownloaded: 5 }];
    eventListener?.({ payload: { id: 2 } });
    expect(await screen.findByText(/downloading/)).toBeTruthy();
    expect(
      screen.getByRole("progressbar", { name: "Download progress 2" }),
    ).toHaveProperty("value", 5);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("cancel_file_download", {
        downloadId: 2,
      }),
    );
    expect(await screen.findByText(/cancelled/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    queue = [{ ...persisted, state: "failed", lastError: "network down" }];
    eventListener?.({ payload: { id: 2 } });
    expect(await screen.findByText("network down")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("retry_file_download", {
        downloadId: 2,
      }),
    );
    queue = [{ ...persisted, state: "complete", bytesDownloaded: 12 }];
    eventListener?.({ payload: { id: 2 } });
    expect(await screen.findByText(/complete/)).toBeTruthy();
  });

  it("renders hostile catalogue filenames as inert text", async () => {
    render(<SharedWithMe />);
    await screen.findByRole("option", { name: "Ari" });
    fireEvent.click(screen.getByRole("button", { name: "Browse / refresh" }));
    const hostile = await screen.findByText(file.display_name);
    expect(hostile.tagName).not.toBe("IMG");
    expect(hostile.textContent).toBe(file.display_name);
    expect(document.querySelector("img")).toBeNull();
  });

  it("renders catalogue loading and fetch-error states", async () => {
    vi.mocked(invoke).mockImplementation((command) =>
      command === "list_catalogue_friends"
        ? (new Promise((resolve) =>
            setTimeout(() => resolve([friend]), 0),
          ) as never)
        : command === "list_file_downloads"
          ? (Promise.resolve([]) as never)
          : (Promise.reject(new Error("offline")) as never),
    );
    render(<SharedWithMe />);
    await screen.findByRole("option", { name: "Ari" });
    fireEvent.click(screen.getByRole("button", { name: "Browse / refresh" }));
    expect((await screen.findByRole("alert")).textContent).toMatch(/offline/);
  });

  it("reports durable queue load failures and lets the user retry", async () => {
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "list_catalogue_friends") return [friend] as never;
      if (command === "list_file_downloads") {
        queueListAttempts++;
        if (queueListAttempts === 1) throw new Error("storage unavailable");
        return [persisted] as never;
      }
      return undefined as never;
    });
    render(<SharedWithMe />);
    expect((await screen.findByRole("alert")).textContent).toContain(
      "Downloads could not be loaded or refreshed.",
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Retry download list" }),
    );
    expect(await screen.findByText(/queued/)).toBeTruthy();
  });
});
