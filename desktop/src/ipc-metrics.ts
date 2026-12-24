import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen as tauriListen, type Event, type UnlistenFn } from "@tauri-apps/api/event";

/**
 * Redacted IPC metrics are opt-in at build time with VITE_BORU_IPC_METRICS=1.
 * Supported boundaries are explicit frontend command invokes and the two UI
 * event subscriptions. Only aggregate counts, durations, and JSON byte sizes
 * are retained in memory; payload objects are never retained or logged.
 */
const enabled = import.meta.env.VITE_BORU_IPC_METRICS === "1";
type Metric = { count: number; elapsedMs: number; payloadBytes: number; sized: number };
const metrics = new Map<string, Metric>();

function jsonBytes(value: unknown): number | undefined {
  try {
    if (value instanceof ArrayBuffer) return value.byteLength;
    if (ArrayBuffer.isView(value)) return value.byteLength;
    const json = JSON.stringify(value);
    return json === undefined ? 0 : new TextEncoder().encode(json).byteLength;
  } catch {
    return undefined;
  }
}
function record(kind: "command" | "event", name: string, elapsedMs: number, sizes: Array<number | undefined>): void {
  if (!enabled) return;
  const metric = metrics.get(`${kind}:${name}`) ?? { count: 0, elapsedMs: 0, payloadBytes: 0, sized: 0 };
  metric.count++;
  metric.elapsedMs += elapsedMs;
  for (const size of sizes) if (size !== undefined) { metric.payloadBytes += size; metric.sized++; }
  metrics.set(`${kind}:${name}`, metric);
}

export async function ipcInvoke<T>(command: string, args?: Parameters<typeof tauriInvoke>[1], options?: Parameters<typeof tauriInvoke>[2]): Promise<T> {
  const invokeOriginal = () => options === undefined
    ? args === undefined ? tauriInvoke<T>(command) : tauriInvoke<T>(command, args)
    : tauriInvoke<T>(command, args, options);
  if (!enabled) return invokeOriginal();
  const inputBytes = jsonBytes(args);
  const started = performance.now();
  try {
    const result = await tauriInvoke<T>(command, args, options);
    record("command", command, performance.now() - started, [inputBytes, jsonBytes(result)]);
    return result;
  } catch (error) {
    record("command", command, performance.now() - started, [inputBytes]);
    throw error;
  }
}

export function ipcListen<T>(eventName: string, handler: (event: Event<T>) => void): Promise<UnlistenFn> {
  if (!enabled) return tauriListen<T>(eventName, handler);
  return tauriListen<T>(eventName, event => {
    const size = jsonBytes(event.payload);
    const started = performance.now();
    try { handler(event); }
    finally { record("event", eventName, performance.now() - started, [size]); }
  });
}

/** Return an immutable snapshot containing metrics only, never payload values. */
export function ipcMetricsSnapshot(): Readonly<Record<string, Readonly<Metric>>> {
  return Object.freeze(Object.fromEntries([...metrics].map(([key, value]) => [key, Object.freeze({ ...value })])));
}
