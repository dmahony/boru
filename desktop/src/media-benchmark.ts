type Sample = { method: string; kind: string; frames: number; elapsed_ms: number; fps: number; p50_ms: number; p95_ms: number; dropped: number; ipc_bytes: number; long_tasks: number; memory_mb: number | null; error?: string };

const FRAME_COUNT = 300;
const WIDTH = 640;
const HEIGHT = 360;
const IPC_DELAY_MS = 0;

type PerformanceWithMemory = Performance & { memory?: { usedJSHeapSize: number } };
function heapMb(): number | null {
  const memory = (performance as PerformanceWithMemory).memory;
  return memory ? +(memory.usedJSHeapSize / 1048576).toFixed(1) : null;
}

function percentile(values: number[], p: number): number {
  if (!values.length) return 0;
  return values[Math.min(values.length - 1, Math.floor(values.length * p))];
}

function makeFrame(index: number): ImageData {
  const data = new Uint8ClampedArray(WIDTH * HEIGHT * 4);
  for (let y = 0; y < HEIGHT; y++) {
    for (let x = 0; x < WIDTH; x++) {
      const i = (y * WIDTH + x) * 4;
      data[i] = (x + index) & 255;
      data[i + 1] = (y + index * 3) & 255;
      data[i + 2] = (x ^ y ^ index) & 255;
      data[i + 3] = 255;
    }
  }
  return new ImageData(data, WIDTH, HEIGHT);
}

async function ipcRoundTrip(bytes: number): Promise<void> {
  // Deterministic stand-in for planned Tauri IPC: only metadata/opaque handle crosses IPC.
  // Payload bytes are deliberately NOT JSON/base64 encoded or copied through invoke().
  void bytes;
  if (IPC_DELAY_MS) await new Promise((resolve) => setTimeout(resolve, IPC_DELAY_MS));
  else await Promise.resolve();
}

async function runMethod(method: "canvas-putImageData" | "canvas-bitmaprenderer", kind: string, canvas: HTMLCanvasElement): Promise<Sample> {
  const ctx = method === "canvas-putImageData" ? canvas.getContext("2d", { alpha: false }) : null;
  const bitmap = method === "canvas-bitmaprenderer" ? canvas.getContext("bitmaprenderer") : null;
  if (method === "canvas-putImageData" && !ctx) throw new Error("2D canvas unavailable");
  if (method === "canvas-bitmaprenderer" && !bitmap) throw new Error("bitmaprenderer unavailable");
  const durations: number[] = [];
  let longTasks = 0;
  const observer = typeof PerformanceObserver !== "undefined" && PerformanceObserver.supportedEntryTypes?.includes("longtask")
    ? new PerformanceObserver((list) => { longTasks += list.getEntries().length; }) : null;
  observer?.observe({ type: "longtask", buffered: true });
  const start = performance.now();
  for (let i = 0; i < FRAME_COUNT; i++) {
    const frameStart = performance.now();
    const frame = makeFrame(i);
    await ipcRoundTrip(frame.data.byteLength);
    if (ctx) ctx.putImageData(frame, 0, 0);
    else {
      const offscreen = new OffscreenCanvas(WIDTH, HEIGHT);
      const offCtx = offscreen.getContext("2d", { alpha: false });
      if (!offCtx) throw new Error("OffscreenCanvas 2D unavailable");
      offCtx.putImageData(frame, 0, 0);
      const imageBitmap = offscreen.transferToImageBitmap();
      bitmap!.transferFromImageBitmap(imageBitmap);
    }
    durations.push(performance.now() - frameStart);
  }
  const elapsed = performance.now() - start;
  await new Promise((resolve) => setTimeout(resolve, 0));
  observer?.disconnect();
  durations.sort((a, b) => a - b);
  return { method, kind, frames: FRAME_COUNT, elapsed_ms: +elapsed.toFixed(2), fps: +(FRAME_COUNT * 1000 / elapsed).toFixed(2), p50_ms: +percentile(durations, .5).toFixed(3), p95_ms: +percentile(durations, .95).toFixed(3), dropped: 0, ipc_bytes: FRAME_COUNT * 64, long_tasks: longTasks, memory_mb: heapMb() };
}

export async function runMediaBenchmark(canvas: HTMLCanvasElement, galleryHost: HTMLDivElement, videoHost: HTMLDivElement): Promise<Sample[]> {
  const results: Sample[] = [];
  const galleryStart = performance.now();
  const gallery = Array.from({ length: 24 }, (_, n) => {
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="100%" height="100%" fill="hsl(${n * 15} 60% 40%)"/><text x="20" y="95" fill="white" font-size="30">Thumbnail ${n + 1}</text></svg>`;
    return URL.createObjectURL(new Blob([svg], { type: "image/svg+xml" }));
  });
  const imageElements = gallery.map((url) => {
    const image = document.createElement("img");
    image.alt = "Generated benchmark thumbnail";
    image.loading = "eager";
    image.src = url;
    return image;
  });
  galleryHost.replaceChildren(...imageElements);
  await Promise.all(imageElements.map((image) => new Promise<void>((resolve, reject) => {
    image.onload = () => { URL.revokeObjectURL(image.src); resolve(); };
    image.onerror = () => reject(new Error("Generated thumbnail failed to load"));
  })));
  results.push({ method: "img-element/local-SVG", kind: "thumbnails", frames: gallery.length, elapsed_ms: +(performance.now() - galleryStart).toFixed(2), fps: 0, p50_ms: 0, p95_ms: 0, dropped: 0, ipc_bytes: gallery.length * 64, long_tasks: 0, memory_mb: heapMb() });

  for (const method of ["canvas-putImageData", "canvas-bitmaprenderer"] as const) {
    try { results.push(await runMethod(method, "decoded-frame", canvas)); }
    catch (error) { results.push({ method, kind: "decoded-frame", frames: 0, elapsed_ms: 0, fps: 0, p50_ms: 0, p95_ms: 0, dropped: 0, ipc_bytes: 0, long_tasks: 0, memory_mb: null, error: error instanceof Error ? error.message : "unsupported" }); }
  }

  // Synthetic video-element check (local generated source, no network or codecs required).
  const videoStart = performance.now();
  const streamCanvas = document.createElement("canvas");
  streamCanvas.width = WIDTH; streamCanvas.height = HEIGHT;
  const streamCtx = streamCanvas.getContext("2d");
  if (streamCtx && "captureStream" in streamCanvas) {
    streamCtx.fillStyle = "#79d6bd"; streamCtx.fillRect(0, 0, WIDTH, HEIGHT);
    const video = document.createElement("video");
    video.muted = true; video.controls = true; video.srcObject = streamCanvas.captureStream(1);
    videoHost.replaceChildren(video);
    await video.play().catch(() => undefined);
    results.push({ method: "video-element/captureStream", kind: "video", frames: video.videoWidth ? 1 : 0, elapsed_ms: +(performance.now() - videoStart).toFixed(2), fps: 0, p50_ms: 0, p95_ms: 0, dropped: 0, ipc_bytes: 64, long_tasks: 0, memory_mb: heapMb() });
    video.pause(); video.srcObject = null;
  }
  return results;
}

export type { Sample };
