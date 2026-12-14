import { invoke as tauriInvoke } from "@tauri-apps/api/core";

const SAMPLE_LIMIT = 4096;
const commandDurations: number[] = [];
let commandCount = 0;
let eventQueued = 0;
let eventQueuePeak = 0;
let eventBacklog = 0;
let eventBacklogPeak = 0;
let subscriptionListenerCount: (() => number) | undefined;

/** Invoke without retaining arguments, results, errors, or command identifiers. */
export async function invoke<T>(...args: Parameters<typeof tauriInvoke>): Promise<T> {
  const started = performance.now();
  try {
    return await tauriInvoke<T>(...args);
  } finally {
    commandCount++;
    commandDurations.push(performance.now() - started);
    if (commandDurations.length > SAMPLE_LIMIT) commandDurations.shift();
  }
}

/** Track only queued event-handler work; event payloads are never inspected. */
export async function processQueuedEvent<T>(work: () => Promise<T>): Promise<T> {
  eventQueued++;
  eventQueuePeak = Math.max(eventQueuePeak, eventQueued);
  try {
    return await work();
  } finally {
    eventQueued--;
  }
}

/**
 * Count events that have arrived but whose handler has not settled yet.
 * `processQueuedEvent` only tracks handler work that has started, so it cannot
 * observe a backlog waiting on the serialized event chain; this counter can.
 */
export function noteEventEnqueued(): void {
  eventBacklog++;
  eventBacklogPeak = Math.max(eventBacklogPeak, eventBacklog);
}

export function noteEventSettled(): void {
  if (eventBacklog > 0) eventBacklog--;
}

/** Register an aggregate listener-count provider (no identities/payloads). */
export function registerSubscriptionListenerCountProvider(provider: () => number): void {
  subscriptionListenerCount = provider;
}

function percentile(sorted: number[], p: number): number {
  if (!sorted.length) return 0;
  return sorted[Math.ceil(p * sorted.length) - 1];
}

/** Returns aggregate-only diagnostics; callers may print this safe object. */
export function instrumentationSnapshot() {
  const sorted = [...commandDurations].sort((a, b) => a - b);
  return Object.freeze({
    commandCount,
    commandSampleCount: sorted.length,
    commandLatencyMs: {
      p50: percentile(sorted, 0.50),
      p95: percentile(sorted, 0.95),
      p99: percentile(sorted, 0.99),
    },
    eventQueueDepth: eventQueued,
    eventQueuePeak,
    eventBacklogDepth: eventBacklog,
    eventBacklogPeak,
    subscriptionListenerCount: subscriptionListenerCount ? subscriptionListenerCount() : 0,
  });
}

/** Reset is intentionally exported for repeatable tests and benchmark runs. */
export function resetInstrumentation(): void {
  commandDurations.length = 0;
  commandCount = 0;
  eventQueued = 0;
  eventQueuePeak = 0;
  eventBacklog = 0;
  eventBacklogPeak = 0;
}

// Expose only aggregate counters/timings so an isolated benchmark harness can
// inspect live production runs without retaining or logging IPC payloads.
type PerformanceDiagnostics = {
  snapshot: typeof instrumentationSnapshot;
  reset: typeof resetInstrumentation;
};
const diagnosticsGlobal = globalThis as typeof globalThis & {
  __boruPerformanceDiagnostics?: PerformanceDiagnostics;
};
Object.defineProperty(diagnosticsGlobal, "__boruPerformanceDiagnostics", {
  value: Object.freeze({ snapshot: instrumentationSnapshot, reset: resetInstrumentation }),
  configurable: false,
  enumerable: false,
  writable: false,
});
