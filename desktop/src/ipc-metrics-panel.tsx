import { useState } from "react";
import { ipcMetricsSnapshot } from "./ipc-metrics";

/** Development-only aggregate readout; values are already payload-redacted. */
export function IpcMetricsPanel() {
  const [snapshot, setSnapshot] = useState<ReturnType<typeof ipcMetricsSnapshot> | null>(null);
  if (!import.meta.env.DEV || import.meta.env.VITE_BORU_IPC_METRICS !== "1") return null;
  return <section aria-label="IPC metrics" className="ipc-metrics-panel">
    <h2>Development IPC metrics</h2>
    <button onClick={() => setSnapshot(ipcMetricsSnapshot())}>Read aggregate snapshot</button>
    {snapshot && <table><thead><tr><th>Operation</th><th>Count</th><th>Elapsed (ms)</th><th>Payload bytes</th><th>Sized</th></tr></thead>
      <tbody>{Object.entries(snapshot).map(([label, metric]) => <tr key={label}><th scope="row">{label}</th><td>{metric.count}</td><td>{metric.elapsedMs.toFixed(2)}</td><td>{metric.payloadBytes}</td><td>{metric.sized}</td></tr>)}</tbody></table>}
  </section>;
}
