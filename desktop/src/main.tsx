import React, { useState } from "react";
import { createRoot } from "react-dom/client";
import { runMediaBenchmark, type Sample } from "./media-benchmark";
import "./style.css";

function App() {
  const [results, setResults] = useState<Sample[]>([]);
  const [running, setRunning] = useState(false);
  const [error, setError] = useState("");
  const canvas = React.useRef<HTMLCanvasElement>(null);
  const gallery = React.useRef<HTMLDivElement>(null);
  const videoHost = React.useRef<HTMLDivElement>(null);
  async function run() {
    if (!canvas.current || !gallery.current || !videoHost.current || running) return;
    setRunning(true); setError(""); setResults([]);
    try { setResults(await runMediaBenchmark(canvas.current, gallery.current, videoHost.current)); }
    catch (e) { setError(e instanceof Error ? e.message : "Benchmark failed"); }
    finally { setRunning(false); }
  }
  return <main className="benchmark">
    <header><div className="mark">B</div><div><h1>Boru media benchmark</h1><p>Local synthetic media; no network or telemetry.</p></div></header>
    <section className="notice"><strong>Prototype limitation:</strong> current Tauri scaffold has no media IPC commands. This harness exercises metadata-only IPC stand-in (64-byte opaque-handle envelope), not the eventual Rust transport. Do not treat these measurements as native IPC results.</section>
    <section className="controls"><button onClick={run} disabled={running}>{running ? "Running…" : "Run benchmark"}</button><span>300 × 640×360 synthetic frames · 24 generated thumbnails · generated video stream</span></section>
    <section className="gallery-section"><h2>Generated thumbnail gallery</h2><div className="gallery" ref={gallery} /></section>
    <section><h2>Generated video</h2><div className="video-preview" ref={videoHost} /></section>
    <canvas ref={canvas} width={640} height={360} aria-label="Synthetic decoded frame output" />
    {error && <p className="error">{error}</p>}
    {results.length > 0 && <><table><thead><tr><th>Workload / method</th><th>Frames/items</th><th>Elapsed ms</th><th>FPS</th><th>p50 ms</th><th>p95 ms</th><th>Long tasks</th><th>JS heap MB</th><th>IPC bytes</th></tr></thead><tbody>{results.map((r) => <tr key={r.method}><td>{r.error ? `unsupported: ${r.error}` : `${r.kind} / ${r.method}`}</td><td>{r.frames}</td><td>{r.elapsed_ms}</td><td>{r.fps}</td><td>{r.p50_ms}</td><td>{r.p95_ms}</td><td>{r.long_tasks}</td><td>{r.memory_mb ?? "unsupported"}</td><td>{r.ipc_bytes}</td></tr>)}</tbody></table><button onClick={() => navigator.clipboard.writeText(JSON.stringify({ userAgent: navigator.userAgent, platform: navigator.platform, results }, null, 2))}>Copy JSON results</button></>}
    <footer>Results are browser/WebView-specific. Run separately on each target OS and record the full runtime version, device, and conditions.</footer>
  </main>;
}

createRoot(document.getElementById("root")!).render(<React.StrictMode><App /></React.StrictMode>);
