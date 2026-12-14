import { beforeEach, describe, expect, it, vi } from "vitest";
import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import {
  instrumentationSnapshot,
  invoke,
  noteEventEnqueued,
  noteEventSettled,
  processQueuedEvent,
  resetInstrumentation,
} from "./instrumentation";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => "ok") }));

describe("desktop instrumentation", () => {
  beforeEach(() => resetInstrumentation());

  it("exposes only the aggregate diagnostics needed by the benchmark harness", () => {
    const diagnostics = (globalThis as typeof globalThis & {
      __boruPerformanceDiagnostics?: { snapshot: typeof instrumentationSnapshot; reset: typeof resetInstrumentation };
    }).__boruPerformanceDiagnostics;
    expect(diagnostics).toBeDefined();
    const snapshot = diagnostics!.snapshot();
    expect(Object.keys(snapshot).sort()).toEqual([
      "commandCount",
      "commandLatencyMs",
      "commandSampleCount",
      "eventBacklogDepth",
      "eventBacklogPeak",
      "eventQueueDepth",
      "eventQueuePeak",
      "subscriptionListenerCount",
    ].sort());
    expect(JSON.stringify(snapshot)).not.toMatch(/payload|commandName|result|error/i);
  });

  it("records aggregate command timing only and never retains arguments or results", async () => {
    await invoke("private_command_name", { secret: "payload-secret" });
    const snapshot = instrumentationSnapshot();
    expect(snapshot.commandCount).toBe(1);
    expect(snapshot.commandSampleCount).toBe(1);
    expect(snapshot.commandLatencyMs.p50).toBeGreaterThanOrEqual(0);
    expect(JSON.stringify(snapshot)).not.toContain("payload-secret");
    expect(JSON.stringify(snapshot)).not.toContain("private_command_name");
    expect(JSON.stringify(snapshot)).not.toContain("ok");
    expect(tauriInvoke).toHaveBeenCalledWith("private_command_name", { secret: "payload-secret" });
  });

  it("reports queue growth while work is pending and returns to zero after drain", async () => {
    let finish!: () => void;
    const pending = processQueuedEvent(() => new Promise<void>((resolve) => { finish = resolve; }));
    expect(instrumentationSnapshot().eventQueueDepth).toBe(1);
    expect(instrumentationSnapshot().eventQueuePeak).toBe(1);
    finish();
    await pending;
    expect(instrumentationSnapshot().eventQueueDepth).toBe(0);
  });

  it("tracks arrived-but-unsettled events separately from started handler work", () => {
    for (let index = 0; index < 3; index++) noteEventEnqueued();
    expect(instrumentationSnapshot().eventBacklogDepth).toBe(3);
    expect(instrumentationSnapshot().eventBacklogPeak).toBe(3);
    noteEventSettled();
    noteEventSettled();
    noteEventSettled();
    expect(instrumentationSnapshot().eventBacklogDepth).toBe(0);
    expect(instrumentationSnapshot().eventBacklogPeak).toBe(3);
  });

  it("reports latency percentiles from bounded samples", async () => {
    await Promise.all(Array.from({ length: 20 }, (_, index) => invoke("small_command", { index })));
    const snapshot = instrumentationSnapshot();
    expect(snapshot.commandCount).toBe(20);
    expect(snapshot.commandSampleCount).toBe(20);
    expect(snapshot.commandLatencyMs.p50).toBeLessThanOrEqual(snapshot.commandLatencyMs.p95);
    expect(snapshot.commandLatencyMs.p95).toBeLessThanOrEqual(snapshot.commandLatencyMs.p99);
  });
});
