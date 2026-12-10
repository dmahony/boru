import { describe, expect, it, vi } from "vitest";
import { createMessageProfileFixture, isDisposableMessageProfileEnabled, runRouteOpenCloseWorkload } from "./message-profile-fixture";

describe("message profiling fixture", () => {
  it("requires the explicit dev flag and disposable-profile query opt-in", () => {
    vi.stubEnv("VITE_MESSAGE_PROFILE_FIXTURE", "1");
    window.history.replaceState({}, "", "/?disposable-profile=1");
    expect(isDisposableMessageProfileEnabled()).toBe(true);
    vi.stubEnv("VITE_MESSAGE_PROFILE_FIXTURE", "0");
    expect(isDisposableMessageProfileEnabled()).toBe(false);
    vi.stubEnv("VITE_MESSAGE_PROFILE_FIXTURE", "1");
    window.history.replaceState({}, "", "/");
    expect(isDisposableMessageProfileEnabled()).toBe(false);
    window.history.replaceState({}, "", "/");
    vi.unstubAllEnvs();
  });

  it("creates exactly 10,000 deterministic messages", () => {
    const first = createMessageProfileFixture();
    const second = createMessageProfileFixture();
    expect(first).toHaveLength(10_000);
    expect(first).toEqual(second);
    expect(first[0]).toMatchObject({ id: "profile-message-00001", body: "Deterministic profiling message 1" });
    expect(first[9_999]).toMatchObject({ id: "profile-message-10000", body: "Deterministic profiling message 10000" });
  });

  it("rejects unbounded or non-integer cycle counts", async () => {
    const open = vi.fn(); const close = vi.fn();
    await expect(runRouteOpenCloseWorkload({ cycles: 10_001, open, close })).rejects.toThrow("cycles must be an integer from 1 to 10000");
    await expect(runRouteOpenCloseWorkload({ cycles: 1.5, open, close })).rejects.toThrow("cycles must be an integer from 1 to 10000");
    expect(open).not.toHaveBeenCalled();
    expect(close).not.toHaveBeenCalled();
  });

  it("invokes each route open and close once per cycle", async () => {
    const open = vi.fn(async () => {});
    const close = vi.fn(async () => {});
    await runRouteOpenCloseWorkload({ cycles: 7, open, close });
    expect(open).toHaveBeenCalledTimes(7);
    expect(close).toHaveBeenCalledTimes(7);
  });
});
