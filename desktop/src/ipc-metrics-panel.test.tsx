import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const snapshot = vi.hoisted(() => vi.fn());
vi.mock("./ipc-metrics", () => ({ ipcMetricsSnapshot: snapshot }));
import { IpcMetricsPanel } from "./ipc-metrics-panel";

afterEach(() => { cleanup(); vi.unstubAllEnvs(); snapshot.mockReset(); });

describe("IPC metrics development surface", () => {
  it("shows only aggregate snapshot fields on explicit development opt-in", () => {
    vi.stubEnv("DEV", true);
    vi.stubEnv("VITE_BORU_IPC_METRICS", "1");
    snapshot.mockReturnValue({ "command:send_message": { count: 2, elapsedMs: 4.25, payloadBytes: 120, sized: 4 } });
    render(<IpcMetricsPanel />);
    fireEvent.click(screen.getByRole("button", { name: "Read aggregate snapshot" }));
    expect(screen.getByText("command:send_message")).toBeTruthy();
    expect(screen.getByText("4.25")).toBeTruthy();
    expect(screen.queryByText(/body|secret|payload contents/i)).toBeNull();
  });

  it.each([
    [false, "1"], [true, "0"], [false, "0"],
  ])("is absent when DEV=%s and opt-in=%s", (dev, enabled) => {
    vi.stubEnv("DEV", dev);
    vi.stubEnv("VITE_BORU_IPC_METRICS", enabled);
    const { container } = render(<IpcMetricsPanel />);
    expect(container.firstChild).toBeNull();
    expect(snapshot).not.toHaveBeenCalled();
  });
});
