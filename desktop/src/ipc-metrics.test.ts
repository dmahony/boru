import { afterEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));

afterEach(() => {
  vi.unstubAllEnvs();
  vi.resetModules();
  mocks.invoke.mockReset();
  mocks.listen.mockReset();
});

async function loadMetrics(enabled: boolean) {
  vi.stubEnv("VITE_BORU_IPC_METRICS", enabled ? "1" : "0");
  vi.resetModules();
  return import("./ipc-metrics");
}

describe("opt-in redacted IPC metrics", () => {
  it("leaves disabled invoke/listen behavior unwrapped and records nothing", async () => {
    const response = { result: "private-value" };
    const unlisten = vi.fn();
    mocks.invoke.mockResolvedValue(response);
    mocks.listen.mockResolvedValue(unlisten);
    const metrics = await loadMetrics(false);
    expect(await metrics.ipcInvoke("private-command", { secret: "user-secret" })).toBe(response);
    const handler = vi.fn();
    expect(await metrics.ipcListen("private-event", handler)).toBe(unlisten);
    type TestEvent = { payload: { secret: string } };
    const event: TestEvent = { payload: { secret: "event-secret" } };
    const registered = mocks.listen.mock.calls[0][1] as (event: TestEvent) => void;
    registered(event);
    expect(handler).toHaveBeenCalledWith(event);
    expect(metrics.ipcMetricsSnapshot()).toEqual({});
  });

  it("aggregates enabled calls without retaining payloads and preserves results/errors/events", async () => {
    const response = { answer: "private-result-secret" };
    const rejection = new Error("original-command-error");
    mocks.invoke.mockResolvedValueOnce(response).mockRejectedValueOnce(rejection);
    let registered: ((event: { payload: unknown }) => void) | undefined;
    const unlisten = vi.fn();
    mocks.listen.mockImplementation(async (_name, handler) => {
      registered = handler;
      return unlisten;
    });
    const metrics = await loadMetrics(true);
    expect(await metrics.ipcInvoke("test-command", { secret: "private-input-secret" })).toBe(response);
    await expect(metrics.ipcInvoke("test-command", { secret: "private-error-input" })).rejects.toBe(rejection);
    const delivered = { payload: { body: "private-event-secret" } };
    const handler = vi.fn();
    expect(await metrics.ipcListen("test-event", handler)).toBe(unlisten);
    registered!(delivered);
    expect(handler).toHaveBeenCalledWith(delivered);

    const snapshot = metrics.ipcMetricsSnapshot();
    expect(snapshot["command:test-command"]).toMatchObject({ count: 2, sized: 3 });
    expect(snapshot["command:test-command"]?.elapsedMs).toBeGreaterThanOrEqual(0);
    expect(snapshot["command:test-command"]?.payloadBytes).toBeGreaterThan(0);
    expect(snapshot["event:test-event"]).toMatchObject({ count: 1, sized: 1 });
    expect(snapshot["event:test-event"]?.elapsedMs).toBeGreaterThanOrEqual(0);
    const serialized = JSON.stringify(snapshot);
    for (const secret of ["private-input-secret", "private-error-input", "private-result-secret", "private-event-secret", "original-command-error"])
      expect(serialized).not.toContain(secret);
    expect(Object.isFrozen(snapshot)).toBe(true);
    expect(Object.isFrozen(snapshot["command:test-command"])).toBe(true);
  });
});
