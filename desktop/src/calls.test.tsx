import { describe, expect, it } from "vitest";
import { reduceCallState } from "./calls";

const empty = { incoming: null, outgoing: null, active: null, status: "", error: "" };

describe("call lifecycle projection", () => {
  it("moves incoming invitations through active and terminal states", () => {
    const offered = reduceCallState(empty, { kind: "incoming", callId: "a", peerId: "peer", callKind: "Video" });
    expect(offered.incoming?.callId).toBe("a");
    const active = reduceCallState(offered, { kind: "active", callId: "a", peerId: "peer", callKind: "Video" });
    expect(active.incoming).toBeNull();
    expect(active.active?.callKind).toBe("Video");
    const ended = reduceCallState(active, { kind: "ended", callId: "a" });
    expect(ended.active).toBeNull();
    expect(ended.status).toBe("Call ended");
  });
  it("shows outgoing ringing and clears rejected/failed calls", () => {
    const starting = { ...empty, outgoing: { callId: "b", peerId: "peer", callKind: "Video" as const } };
    const ringing = reduceCallState(starting, { kind: "outgoingRinging", callId: "b", peerId: "peer" });
    expect(ringing.outgoing?.callId).toBe("b");
    expect(ringing.outgoing?.callKind).toBe("Video");
    const failed = reduceCallState(ringing, { kind: "failed", callId: "b", reason: "Rejected" });
    expect(failed.outgoing).toBeNull();
    expect(failed.error).toBe("Rejected");
  });
  it("ignores stale terminal and media events for another call", () => {
    const active = reduceCallState(empty, { kind: "active", callId: "current", peerId: "peer", callKind: "Voice" });
    expect(reduceCallState(active, { kind: "ended", callId: "old" })).toBe(active);
    expect(reduceCallState(active, { kind: "connecting", callId: "old" })).toBe(active);
    expect(reduceCallState(active, { kind: "mediaStateChanged", callId: "old", audioMuted: true })).toBe(active);
  });
});
