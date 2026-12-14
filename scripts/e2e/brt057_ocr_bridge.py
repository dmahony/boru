#!/usr/bin/env python3
"""Loopback OCR bridge for the BRT-057 owner UI adapter.

The application host does not carry an OCR engine, so this process exposes the
controller's ``tesseract`` on a loopback-only HTTP endpoint that the coordinator
reaches through an SSH reverse tunnel. Requests carry one bounded PNG plus a
window-relative crop rectangle and a set of integer/near-integer scales; replies
carry only TSV word boxes. Images, labels and results are never logged.
"""
from __future__ import annotations

import base64
import io
import json
import subprocess
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from PIL import Image

MAX_BODY_BYTES = 16 * 1024 * 1024
_LANCZOS = getattr(Image, "Resampling", Image).LANCZOS
MAX_SCALES = 3
# A control's own label is read as one heavily magnified single word.
MAX_SCALE = 6.0
TESSERACT_TIMEOUT = 20.0


def _decode(payload: dict) -> Image.Image:
    raw = base64.b64decode(payload["png_b64"], validate=True)
    if not raw or len(raw) > MAX_BODY_BYTES:
        raise ValueError("capture size invalid")
    if not raw.startswith(b"\x89PNG\r\n\x1a\n"):
        raise ValueError("capture is not a PNG")
    image = Image.open(io.BytesIO(raw))
    image.load()
    return image.convert("RGB")


def _crop(image: Image.Image, box: list[int]) -> Image.Image:
    if not isinstance(box, list) or len(box) != 4 or not all(isinstance(v, int) for v in box):
        raise ValueError("crop rectangle invalid")
    x, y, w, h = box
    if w <= 0 or h <= 0 or x < 0 or y < 0 or x + w > image.width or y + h > image.height:
        raise ValueError("crop rectangle outside capture")
    return image.crop((x, y, x + w, y + h))


def ocr(payload: dict) -> dict:
    image = _crop(_decode(payload), payload.get("crop", [0, 0, 0, 0]))
    scales = payload.get("scales") or [1.0]
    if not isinstance(scales, list) or not 1 <= len(scales) <= MAX_SCALES:
        raise ValueError("scale list invalid")
    psm = str(payload.get("psm") or "11")
    if psm not in {"6", "7", "8", "11"}:
        raise ValueError("page segmentation mode invalid")
    threshold = payload.get("threshold")
    if threshold is not None and not isinstance(threshold, int):
        raise ValueError("threshold invalid")
    results = []
    for scale in scales:
        if not isinstance(scale, (int, float)) or not 1.0 <= float(scale) <= MAX_SCALE:
            raise ValueError("scale invalid")
        prepared = image
        if threshold is not None:
            prepared = prepared.convert("L").point(
                lambda value: 0 if value > threshold else 255).convert("RGB")
        scaled = prepared if float(scale) == 1.0 else prepared.resize(
            (round(prepared.width * scale), round(prepared.height * scale)), _LANCZOS)
        buffer = io.BytesIO()
        scaled.save(buffer, format="PNG")
        completed = subprocess.run(
            ["tesseract", "stdin", "stdout", "--psm", psm, "tsv"],
            input=buffer.getvalue(), capture_output=True, timeout=TESSERACT_TIMEOUT,
        )
        if completed.returncode != 0:
            raise RuntimeError("tesseract failed")
        results.append({"scale": float(scale), "tsv": completed.stdout.decode("utf-8", "replace")})
    return {"crop": payload["crop"], "results": results}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_args):  # never log request lines (may hold captures)
        return

    def do_POST(self):
        handler = {"/ocr": ocr}.get(self.path)
        if handler is None:
            self.send_error(404)
            return
        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            length = 0
        if not 0 < length <= MAX_BODY_BYTES:
            self.send_error(413)
            return
        try:
            body = json.loads(self.rfile.read(length))
            payload = json.dumps(handler(body)).encode()
        except Exception as exc:  # bounded, class-only diagnostics
            payload = json.dumps({"error": type(exc).__name__}).encode()
            self.send_response(400)
        else:
            self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)


def main() -> int:
    if len(sys.argv) != 2 or not sys.argv[1].isdigit():
        print("usage: brt057_ocr_bridge.py <loopback-port>", file=sys.stderr)
        return 2
    port = int(sys.argv[1])
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    server.daemon_threads = True
    print(json.dumps({"bridge": "listening", "port": port}), flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
