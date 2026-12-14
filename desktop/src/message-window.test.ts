// @vitest-environment node
import { describe, expect, it } from "vitest";
import type { MessageDto } from "./contract";
import { ESTIMATED_MESSAGE_HEIGHT, compareMessageIds, compareMessages, mergeNewest, messageWindow, prependOlder } from "./message-window";

const message = (id: string, timestamp_ms: number, body = `body ${id}`): MessageDto => ({ id, conversation_id: "c", sender_id: "peer", timestamp_ms, kind: "text", body, delivery_status: null, attachment_handle: null });

describe("messageWindow", () => {
  it("renders a bounded window around the viewport top", () => {
    const heights = Array.from({ length: 100 }, () => ESTIMATED_MESSAGE_HEIGHT);
    const geometry = messageWindow(heights, 0, 300, 2);
    expect(geometry.start).toBe(0);
    expect(geometry.topSpacer).toBe(0);
    // 300px viewport covers rows 0..4, plus two overscan rows.
    expect(geometry.end).toBe(7);
    expect(geometry.bottomSpacer).toBe((100 - 7) * ESTIMATED_MESSAGE_HEIGHT);
  });

  it("keeps the window bounded in the middle of a 10k history", () => {
    const heights = Array.from({ length: 10_000 }, () => ESTIMATED_MESSAGE_HEIGHT);
    const total = 10_000 * ESTIMATED_MESSAGE_HEIGHT;
    const geometry = messageWindow(heights, total / 2, 800);
    expect(geometry.end - geometry.start).toBeLessThanOrEqual(800 / ESTIMATED_MESSAGE_HEIGHT + 1 + 16);
    expect(geometry.topSpacer).toBe(geometry.start * ESTIMATED_MESSAGE_HEIGHT);
    expect(geometry.bottomSpacer).toBe((10_000 - geometry.end) * ESTIMATED_MESSAGE_HEIGHT);
    expect(geometry.start).toBeGreaterThan(0);
    expect(geometry.end).toBeLessThan(10_000);
  });

  it("clamps the last window to the end of history", () => {
    const heights = Array.from({ length: 100 }, () => ESTIMATED_MESSAGE_HEIGHT);
    const total = 100 * ESTIMATED_MESSAGE_HEIGHT;
    const geometry = messageWindow(heights, total, 300, 2);
    expect(geometry.end).toBe(100);
    expect(geometry.bottomSpacer).toBe(0);
  });

  it("uses measured heights instead of the estimate", () => {
    const heights = [10, 500, 10, 10, 10];
    const geometry = messageWindow(heights, 0, 20, 0);
    expect(geometry.start).toBe(0);
    expect(geometry.end).toBe(2);
    expect(geometry.bottomSpacer).toBe(30);
  });

  it("returns an empty geometry for empty history", () => {
    expect(messageWindow([], 0, 300)).toEqual({ start: 0, end: 0, topSpacer: 0, bottomSpacer: 0 });
  });
});

describe("history merge helpers", () => {
  it("orders messages by timestamp then decimal id", () => {
    const messages = [message("10", 2), message("9", 1), message("11", 1)];
    expect(messages.slice().sort(compareMessages).map(value => value.id)).toEqual(["9", "11", "10"]);
    expect(compareMessageIds("9", "11")).toBeLessThan(0);
    expect(compareMessageIds("11", "11")).toBe(0);
  });

  it("merges a newest page without duplicates or reordering", () => {
    const current = [message("1", 1), message("2", 2)];
    const incoming = [message("2", 2), message("3", 3)];
    const merged = mergeNewest(current, incoming);
    expect(merged.map(value => value.id)).toEqual(["1", "2", "3"]);
    expect(mergeNewest(current, incoming.slice(0, 1))).toBe(current);
  });

  it("prepends an older page and ignores already-loaded rows", () => {
    const current = [message("5", 5), message("6", 6)];
    const older = [message("3", 3), message("4", 4)];
    expect(prependOlder(current, older).map(value => value.id)).toEqual(["3", "4", "5", "6"]);
    expect(prependOlder(current, [message("6", 6)])).toBe(current);
  });
});
