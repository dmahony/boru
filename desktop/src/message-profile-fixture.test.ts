import { describe, expect, it, vi } from "vitest";
import { createMessageProfileFixture, runRouteOpenCloseWorkload } from "./message-profile-fixture";

describe("message profiling fixture", () => {
  it("creates exactly 10,000 deterministic messages", () => {
    const first = createMessageProfileFixture();
    const second = createMessageProfileFixture();
    expect(first).toHaveLength(10_000);
    expect(first).toEqual(second);
    expect(first[0]).toMatchObject({ id: "profile-message-00001", body: "Deterministic profiling message 1" });
    expect(first[9_999]).toMatchObject({ id: "profile-message-10000", body: "Deterministic profiling message 10000" });
  });

  it("invokes each route open and close once per cycle", async () => {
    const open = vi.fn(async () => {});
    const close = vi.fn(async () => {});
    await runRouteOpenCloseWorkload({ cycles: 7, open, close });
    expect(open).toHaveBeenCalledTimes(7);
    expect(close).toHaveBeenCalledTimes(7);
  });
});
