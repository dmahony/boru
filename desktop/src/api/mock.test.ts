import { describe, expect, it } from "vitest";
import { mockAdapter } from "./mock";

describe("mock API adapter", () => {
  it("returns stable fixture data without browser APIs", async () => {
    expect(await mockAdapter.listChats()).toEqual(
      await mockAdapter.listChats(),
    );
    expect(await mockAdapter.getProfile()).toEqual({
      displayName: "Boru User",
      peerId: "boru:demo-peer-id",
    });
    expect((await mockAdapter.listRooms()).length).toBeGreaterThan(0);
  });
});
