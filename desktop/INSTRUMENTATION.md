# Desktop instrumentation

The React/Tauri frontend wraps its Tauri `invoke` calls with `src/instrumentation.ts`. It retains at most 4,096 elapsed-time samples in memory and reports aggregate call count and p50/p95/p99 latency; it never stores command names, arguments, results, or errors. The UI event subscription chain tracks current and peak pending handler count (not event contents). Nothing is written to disk or printed automatically.

For repeatable synthetic validation from `desktop/`:

```sh
pnpm exec vitest run src/instrumentation.test.ts
```

The test exercises a burst of small IPC calls, percentile ordering, absence of command/payload/result data in the diagnostics object, queue growth while a handler is pending, and return to zero after it drains. In an isolated running frontend, read only the safe aggregate snapshot with `window.__boruPerformanceDiagnostics.snapshot()`; after stopping load, poll until `eventQueueDepth` reaches zero. `window.__boruPerformanceDiagnostics.reset()` clears the in-memory counters/samples for repeat runs.

This is renderer-side measurement of wrapped frontend invokes and queued UI event handling; it is not a measurement of native Tauri dispatch or events not routed through `SubscriptionManager`. The Iced frontend does not use this React/Tauri instrumentation.
