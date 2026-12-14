#!/usr/bin/env python3
"""Bounded owner-side UI adapter for the BRT-057 native membership flow.

The adapter owns no application state and never writes application material. It
only

* captures a window that belongs to a PID the coordinator started,
* locates a *unique, high-confidence* visible label in that capture via OCR,
* clicks or types into the verified control with X11 input (XTEST),
* reads the display clipboard in memory for handoff to the cold-start ingress.

Every operation is bounded by a timeout. Ambiguous, low-confidence or absent
labels fail closed (``OwnerUiError``); nothing here guesses coordinates. Label
text around a capture, invitation material, peer keys and clipboard contents are
never written to stdout, stderr or files.
"""
from __future__ import annotations

import base64
import csv
import http.client
import io
import json
import os
import subprocess
import tempfile
import time
from typing import Iterable

MAX_CAPTURE_BYTES = 16 * 1024 * 1024
MIN_CONFIDENCE = 85.0
CAPTURE_TIMEOUT = 15.0
INPUT_TIMEOUT = 15.0
CLIPBOARD_TIMEOUT = 10.0
MIN_TEXT_SCALES = (2.0,)
FOCUSED_SCALES = (3.0,)
CROP_PAD = 24
# Iced drops keys sent faster than ~40 ms apart; 60 ms keeps long keys intact.
TYPING_DELAY_MS = 60
# Iced drops the first keystrokes that arrive before it handles the focus event.
FOCUS_SETTLE_SECONDS = 0.6
BAND_HEIGHT = 224
BAND_OVERLAP = 64
MERGE_DISTANCE = 48
CONTEXT_PANE_WIDTH = 380


class OwnerUiError(RuntimeError):
    """A bounded owner-UI operation could not be completed safely."""


# ── OCR transport ────────────────────────────────────────────────────────────

def _ocr_endpoint() -> tuple[str, int] | None:
    raw = os.environ.get("BORU_OCR_ENDPOINT", "").strip()
    if not raw:
        return None
    host, _, port = raw.rpartition(":")
    if not host or not port.isdigit():
        raise OwnerUiError("BORU_OCR_ENDPOINT must be host:port")
    return host, int(port)


def _ocr_remote(png: bytes, crop: list[int], scales: Iterable[float],
                psm: str = "11", threshold: int | None = None) -> list[dict]:
    endpoint = _ocr_endpoint()
    if endpoint is None:
        raise OwnerUiError("bounded OCR bridge is not configured")
    host, port = endpoint
    body = json.dumps({"png_b64": base64.b64encode(png).decode(), "crop": crop,
                       "scales": list(scales), "psm": psm,
                       "threshold": threshold}).encode()
    conn = http.client.HTTPConnection(host, port, timeout=CAPTURE_TIMEOUT + 10.0)
    try:
        conn.request("POST", "/ocr", body=body, headers={"Content-Type": "application/json"})
        response = conn.getresponse()
        payload = json.loads(response.read())
    except (OSError, http.client.HTTPException, ValueError):
        raise OwnerUiError("bounded OCR bridge call failed") from None
    finally:
        conn.close()
    if response.status != 200 or not isinstance(payload, dict) or "results" not in payload:
        raise OwnerUiError("bounded OCR bridge returned no word boxes")
    return payload["results"]


def _ocr_local(png: bytes, crop: list[int], scales: Iterable[float],
               psm: str = "11", threshold: int | None = None) -> list[dict]:
    """Same contract as the bridge, for a host that carries tesseract."""
    from PIL import Image  # local-only dependency

    lanczos = getattr(Image, "Resampling", Image).LANCZOS
    image = Image.open(io.BytesIO(png)).convert("RGB")
    x, y, w, h = crop
    region = image.crop((x, y, x + w, y + h))
    results = []
    for scale in scales:
        prepared = region
        if threshold is not None:
            prepared = prepared.convert("L").point(
                lambda value: 0 if value > threshold else 255).convert("RGB")
        scaled = prepared if float(scale) == 1.0 else prepared.resize(
            (round(prepared.width * scale), round(prepared.height * scale)), lanczos)
        buffer = io.BytesIO()
        scaled.save(buffer, format="PNG")
        try:
            completed = subprocess.run(["tesseract", "stdin", "stdout", "--psm", psm, "tsv"],
                                       input=buffer.getvalue(), capture_output=True,
                                       timeout=CAPTURE_TIMEOUT + 10.0)
        except (OSError, subprocess.TimeoutExpired):
            raise OwnerUiError("bounded OCR engine call failed") from None
        if completed.returncode != 0:
            raise OwnerUiError("bounded OCR engine failed")
        results.append({"scale": float(scale), "tsv": completed.stdout.decode("utf-8", "replace")})
    return results


def ocr_word_boxes(png: bytes, crop: list[int],
                   scales: Iterable[float] = MIN_TEXT_SCALES, psm: str = "11",
                   threshold: int | None = None) -> list[dict]:
    """Read one crop. ``threshold`` inverts luminance for light-on-accent text."""
    if _ocr_endpoint() is not None:
        return _ocr_remote(png, crop, scales, psm, threshold)
    return _ocr_local(png, crop, scales, psm, threshold)


# ── word-box matching (fail-closed) ──────────────────────────────────────────

def tsv_lines(tsv: str) -> list[list[dict]]:
    """Group level-5 Tesseract rows into rendered text lines."""
    lines: dict[tuple[str, str, str, str], list[dict]] = {}
    for row in csv.DictReader(io.StringIO(tsv), delimiter="\t", quoting=csv.QUOTE_NONE):
        if row.get("level") != "5" or not (row.get("text") or "").strip():
            continue
        key = (row.get("page_num", ""), row.get("block_num", ""),
               row.get("par_num", ""), row.get("line_num", ""))
        lines.setdefault(key, []).append(row)  # type: ignore[arg-type]
    return list(lines.values())


def _box(words: list[dict]) -> tuple[int, int, int, int]:
    left = min(int(w["left"]) for w in words)
    top = min(int(w["top"]) for w in words)
    right = max(int(w["left"]) + int(w["width"]) for w in words)
    bottom = max(int(w["top"]) + int(w["height"]) for w in words)
    return left, top, right, bottom


def _center(box: tuple[int, int, int, int]) -> tuple[int, int]:
    left, top, right, bottom = box
    return (left + right) // 2, (top + bottom) // 2


def _groups(lines: list[list[dict]], words: list[str]) -> list[list[dict]]:
    """Return every consecutive word run that equals ``words`` (casefolded)."""
    hits = []
    for line in lines:
        for index in range(len(line) - len(words) + 1):
            group = line[index:index + len(words)]
            if [w["text"].casefold() for w in group] == words:
                hits.append(group)
    return hits


def locate_label(tsv: str, label: str) -> tuple[int, int, int, int]:
    """Return the unique high-confidence box of ``label`` in unscaled pixels."""
    needle = label.casefold().split()
    if not needle:
        raise OwnerUiError("empty label")
    hits = _groups(tsv_lines(tsv), needle)
    if len(hits) != 1:
        raise OwnerUiError("label is absent or not unique")
    if any(float(word["conf"]) < MIN_CONFIDENCE for word in hits[0]):
        raise OwnerUiError("label match is not high confidence")
    return _box(hits[0])


def _normalize(text: str) -> str:
    return "".join(ch for ch in text.casefold() if ch.isalnum())


def locate_token(tsv: str, token: str) -> tuple[int, int, int, int]:
    """Return the unique high-confidence box carrying ``token``.

    The token is compared against each rendered line with spaces and
    punctuation removed, so multi-word controls ("Peer public key…") and
    single-token names both match; the box is the minimized word span.
    """
    needle = _normalize(token)
    if len(needle) < 6:
        raise OwnerUiError("correlation token is too short")
    hits: list[list[dict]] = []
    for line in tsv_lines(tsv):
        spans: list[tuple[int, int, dict]] = []
        joined = ""
        for word in line:
            normalized = _normalize(word["text"])
            spans.append((len(joined), len(joined) + len(normalized), word))
            joined += normalized
        start = joined.find(needle)
        while start != -1:
            covered = [word for first, last, word in spans if last > start and first < start + len(needle)]
            if covered:
                hits.append(covered)
            start = joined.find(needle, start + len(needle))
    if len(hits) != 1:
        raise OwnerUiError("token is absent or not unique")
    if any(float(word["conf"]) < MIN_CONFIDENCE for word in hits[0]):
        raise OwnerUiError("token match is not high confidence")
    return _box(hits[0])


# ── PID-owned window control ─────────────────────────────────────────────────

def _run(argv: list[str], env: dict, timeout: float, stdin: bytes | None = None,
         capture: bool = True, require_success: bool = False) -> subprocess.CompletedProcess:
    try:
        completed = subprocess.run(argv, input=stdin, capture_output=capture, timeout=timeout,
                                   env=env,
                                   stdin=subprocess.DEVNULL if stdin is None else None)
        if require_success and completed.returncode != 0:
            raise OwnerUiError("bounded X11 command failed")
        return completed
    except subprocess.TimeoutExpired:
        raise OwnerUiError("bounded X11 command timed out") from None
    except (OSError, ValueError):
        raise OwnerUiError("bounded X11 tool unavailable") from None


class OwnerWindow:
    """One window owned by ``pid`` on private display ``display``."""

    def __init__(self, display: str, pid: int, timeout: float = CAPTURE_TIMEOUT):
        self.display = display
        self.pid = pid
        self.timeout = timeout
        self.env = {**os.environ, "DISPLAY": display}

    # ── window discovery / geometry ──────────────────────────────────
    def window_id(self) -> str:
        completed = _run(["xdotool", "search", "--onlyvisible", "--name", "."],
                         self.env, self.timeout)
        for candidate in completed.stdout.decode().split():
            owner = _run(["xdotool", "getwindowpid", candidate], self.env, self.timeout)
            if owner.stdout.decode().strip() == str(self.pid):
                geometry = self._geometry(candidate)
                if geometry[2] > 200 and geometry[3] > 200:
                    return candidate
        raise OwnerUiError("no PID-owned application window is viewable")

    def _geometry(self, window: str) -> tuple[int, int, int, int]:
        completed = _run(["xdotool", "getwindowgeometry", "--shell", window],
                         self.env, self.timeout)
        values = {}
        for line in completed.stdout.decode().splitlines():
            key, _, value = line.partition("=")
            if value.strip().lstrip("-").isdigit():
                values[key] = int(value)
        if not {"X", "Y", "WIDTH", "HEIGHT"} <= values.keys():
            raise OwnerUiError("owned window geometry is unavailable")
        return values["X"], values["Y"], values["WIDTH"], values["HEIGHT"]

    def geometry(self) -> tuple[str, tuple[int, int, int, int]]:
        window = self.window_id()
        return window, self._geometry(window)

    # ── capture / locate ─────────────────────────────────────────────
    def capture(self) -> tuple[bytes, tuple[int, int, int, int]]:
        window, (x, y, width, height) = self.geometry()
        completed = _run(["import", "-window", "root", "png:-"], self.env, self.timeout)
        png = completed.stdout
        if not png.startswith(b"\x89PNG\r\n\x1a\n") or len(png) > MAX_CAPTURE_BYTES:
            raise OwnerUiError("bounded window capture is unavailable")
        return png, (x, y, width, height)

    def _locate_box(self, finder, *, offset: tuple[int, int] = (0, 0),
                    size: tuple[int, int] | None = None,
                    scales: Iterable[float] = MIN_TEXT_SCALES,
                    psm: str = "11") -> tuple[int, int, int, int]:
        """Locate a label inside an optional window-relative sub-rectangle.

        The region is read as overlapping horizontal bands: small crops are far
        more stable for Tesseract's layout analysis than one full-window pass,
        and a control seen twice is merged before uniqueness is enforced.
        """
        _, (_, _, width, height) = self.geometry()
        offset_x, offset_y = offset
        if size is None:
            crop_width, crop_height = width - offset_x, height - offset_y
        else:
            crop_width, crop_height = int(size[0]), int(size[1])
        if crop_width <= 0 or crop_height <= 0:
            raise OwnerUiError("bounded OCR region is empty")
        left_edge = max(0, offset_x)
        top_edge = max(0, offset_y)
        right_edge = min(width, offset_x + crop_width)
        bottom_edge = min(height, offset_y + crop_height)
        png, (origin_x, origin_y, _, _) = self.capture()
        for attempt in (scales, (1.0,)) if tuple(scales) != (1.0,) else (scales,):
            try:
                return self._match_bands(png, (origin_x, origin_y), finder, left_edge,
                                         top_edge, right_edge, bottom_edge, width,
                                         height, attempt, psm)
            except OwnerUiError:
                continue
        raise OwnerUiError("label is absent or not unique in the owned window")

    def _match_bands(self, png: bytes, origin: tuple[int, int], finder, left_edge: int,
                     top_edge: int, right_edge: int, bottom_edge: int, width: int,
                     height: int, scales: Iterable[float],
                     psm: str) -> tuple[int, int, int, int]:
        origin_x, origin_y = origin
        band_height = min(BAND_HEIGHT, bottom_edge - top_edge)
        stride = max(1, band_height - BAND_OVERLAP)
        found: list[tuple[int, int, int, int]] = []
        problem = None
        top = top_edge
        while top < bottom_edge:
            band_bottom = min(bottom_edge, top + band_height)
            # A small margin above/below keeps text off the crop edge.
            pad_top = max(0, top - CROP_PAD)
            pad_bottom = min(height, band_bottom + CROP_PAD)
            crop = [origin_x + left_edge, origin_y + pad_top,
                    right_edge - left_edge, pad_bottom - pad_top]
            for result in ocr_word_boxes(png, crop, scales, psm):
                scale = float(result.get("scale") or 1.0)
                if scale <= 0:
                    raise OwnerUiError("bounded OCR scale invalid")
                try:
                    left, upper, right, lower = finder(result.get("tsv") or "")
                except OwnerUiError as exc:
                    problem = exc
                    continue
                box = (int(left_edge + left / scale), int(pad_top + upper / scale),
                       int(left_edge + right / scale), int(pad_top + lower / scale))
                center = ((box[0] + box[2]) // 2, (box[1] + box[3]) // 2)
                if not (left_edge <= center[0] <= right_edge and top <= center[1] <= band_bottom):
                    continue
                if not (0 <= box[0] and 0 <= box[1] and box[2] <= width and box[3] <= height):
                    continue
                if any(abs(center[0] - ((other[0] + other[2]) // 2)) < MERGE_DISTANCE
                       and abs(center[1] - ((other[1] + other[3]) // 2)) < MERGE_DISTANCE
                       for other in found):
                    continue
                found.append(box)
            if band_bottom >= bottom_edge:
                break
            top += stride
        if len(found) != 1:
            raise problem or OwnerUiError("label is absent or not unique in the owned window")
        return found[0]

    @staticmethod
    def _box_center(box: tuple[int, int, int, int]) -> tuple[int, int]:
        return (box[0] + box[2]) // 2, (box[1] + box[3]) // 2

    def _locate(self, finder, label: str, **kwargs) -> tuple[int, int]:
        return self._box_center(self._locate_box(finder, **kwargs))

    def find(self, label: str) -> tuple[int, int]:
        """Locate ``label`` window-relative, failing closed on ambiguity."""
        return self._locate(lambda tsv: locate_label(tsv, label), label)

    def find_token(self, token: str) -> tuple[int, int]:
        return self._locate(lambda tsv: locate_token(tsv, token), token)

    def find_box(self, label: str) -> tuple[int, int, int, int]:
        """Verified box of a label or a correlation token (fail-closed)."""
        try:
            return self._locate_box(lambda tsv: locate_label(tsv, label))
        except OwnerUiError:
            return self._locate_box(lambda tsv: locate_token(tsv, label))

    def find_right_of(self, anchor: str, label: str, *, pads: tuple[int, ...] = (12, 16, 22),
                      threshold: int | None = None) -> tuple[int, int]:
        """Locate a control rendered on the same row to the right of ``anchor``.

        The candidate strips are derived from the already-verified anchor box, so
        this is a bounded screenshot of one row rather than a guessed
        coordinate; the target must still be a unique high-confidence label
        match. Row height is tried tightly first so a neighbouring text line is
        never merged into the same OCR line.
        """
        return self.find_right_of_box(self.find_box(anchor), label, pads=pads,
                                      threshold=threshold)

    def find_right_of_box(self, box: tuple[int, int, int, int], label: str,
                          *, pads: tuple[int, ...] = (12, 16, 22),
                          threshold: int | None = None) -> tuple[int, int]:
        """Same as :meth:`find_right_of` for an already-verified anchor box."""
        _, (origin_x, origin_y, width, height) = self.geometry()
        left = box[2] + 4
        if left >= width:
            raise OwnerUiError("no bounded region right of the anchor")
        center_y = (box[1] + box[3]) // 2
        png, _ = self.capture()
        problem: Exception | None = None
        for pad in pads:
            top = max(0, center_y - pad)
            bottom = min(height, center_y + pad)
            found: list[tuple[int, int, int, int]] = []
            chunk_width, stride = 420, 380
            offset = left
            while offset < width:
                chunk = min(chunk_width, width - offset)
                crop = [origin_x + offset, origin_y + top, chunk, bottom - top]
                for result in ocr_word_boxes(png, crop, FOCUSED_SCALES, "7", threshold):
                    scale = float(result.get("scale") or 1.0)
                    try:
                        hit = locate_label(result.get("tsv") or "", label)
                    except OwnerUiError as exc:
                        problem = exc
                        continue
                    window_box = (int(offset + hit[0] / scale), int(top + hit[1] / scale),
                                  int(offset + hit[2] / scale), int(top + hit[3] / scale))
                    center = ((window_box[0] + window_box[2]) // 2,
                              (window_box[1] + window_box[3]) // 2)
                    if any(abs(center[0] - ((other[0] + other[2]) // 2)) < MERGE_DISTANCE
                           and abs(center[1] - ((other[1] + other[3]) // 2)) < MERGE_DISTANCE
                           for other in found):
                        continue
                    found.append(window_box)
                offset += stride
            if len(found) == 1:
                return self._box_center(found[0])
            if len(found) > 1:
                problem = OwnerUiError("label is not unique right of the anchor")
        raise problem or OwnerUiError("label is absent right of the anchor")

    def find_left_of_box(self, box: tuple[int, int, int, int], label: str,
                         *, pads: tuple[int, ...] = (12, 16, 22),
                         threshold: int | None = None) -> tuple[int, int]:
        """Locate a control on the anchor row to the left of a verified box."""
        _, (origin_x, origin_y, width, height) = self.geometry()
        left_limit = box[0] - 4
        if left_limit <= 0:
            raise OwnerUiError("no bounded region left of the anchor")
        center_y = (box[1] + box[3]) // 2
        png, _ = self.capture()
        problem: Exception | None = None
        for pad in pads:
            top = max(0, center_y - pad)
            bottom = min(height, center_y + pad)
            # Walk leftwards in bounded chunks so the strip never gets wide.
            right = left_limit
            found: list[tuple[int, int, int, int]] = []
            while right > 0:
                start = max(0, right - 420)
                crop = [origin_x + start, origin_y + top, right - start, bottom - top]
                for result in ocr_word_boxes(png, crop, FOCUSED_SCALES, "7", threshold):
                    scale = float(result.get("scale") or 1.0)
                    try:
                        hit = locate_label(result.get("tsv") or "", label)
                    except OwnerUiError as exc:
                        problem = exc
                        continue
                    window_box = (int(start + hit[0] / scale), int(top + hit[1] / scale),
                                  int(start + hit[2] / scale), int(top + hit[3] / scale))
                    center = ((window_box[0] + window_box[2]) // 2,
                              (window_box[1] + window_box[3]) // 2)
                    if any(abs(center[0] - ((other[0] + other[2]) // 2)) < MERGE_DISTANCE
                           and abs(center[1] - ((other[1] + other[3]) // 2)) < MERGE_DISTANCE
                           for other in found):
                        continue
                    found.append(window_box)
                right = start
                if right <= 0:
                    break
            if len(found) == 1:
                return self._box_center(found[0])
            if len(found) > 1:
                problem = OwnerUiError("label is not unique left of the anchor")
        raise problem or OwnerUiError("label is absent left of the anchor")

    def click_left_of(self, anchor: str, label: str, *, threshold: int | None = None,
                      ) -> tuple[int, int]:
        point = self.find_left_of_box(self.find_box(anchor), label, threshold=threshold)
        self.click(*point)
        return point

    def find_below_box(self, box: tuple[int, int, int, int], token: str,
                       *, pads: tuple[int, ...] = (26, 40)) -> tuple[int, int]:
        """Locate a control in the short band directly under a verified anchor box.

        Form fields render their placeholder on the row below the field label;
        reading only that band keeps the label from matching the same words.
        """
        _, (origin_x, origin_y, width, height) = self.geometry()
        png, _ = self.capture()
        problem: Exception | None = None
        for pad in pads:
            top = min(height, box[3] + 4)
            bottom = min(height, top + 2 * pad)
            if bottom - top < 16:
                raise OwnerUiError("no bounded region below the anchor")
            for result in ocr_word_boxes(png, [origin_x, origin_y + top, width, bottom - top],
                                         (2.0, 3.0), "7"):
                scale = float(result.get("scale") or 1.0)
                try:
                    hit = locate_token(result.get("tsv") or "", token)
                except OwnerUiError as exc:
                    problem = exc
                    continue
                window_box = (int(hit[0] / scale), int(top + hit[1] / scale),
                              int(hit[2] / scale), int(top + hit[3] / scale))
                if not (0 <= window_box[1] and window_box[3] <= height):
                    continue
                return self._box_center(window_box)
        raise problem or OwnerUiError("field is absent below the anchor")

    def click_below_box(self, box: tuple[int, int, int, int], token: str) -> tuple[int, int]:
        point = self.find_below_box(box, token)
        self.click(*point)
        return point

    def find_in_left_pane(self, label: str, pane_width: int = CONTEXT_PANE_WIDTH) -> tuple[int, int]:
        """Locate ``label`` uniquely inside the left context pane.

        Screens render some actions twice (context pane and main panel); scoping
        to the pane keeps the click on the control the label names while still
        requiring a unique high-confidence match.
        """
        _, (_, _, width, height) = self.geometry()
        return self._locate(lambda tsv: locate_label(tsv, label), label,
                            size=(min(pane_width, width), height))

    def click_left_pane(self, label: str) -> tuple[int, int]:
        point = self.find_in_left_pane(label)
        self.click(*point)
        return point

    def wait_left_pane(self, label: str, timeout: float = 30.0) -> tuple[int, int]:
        return self._wait(lambda: self.find_in_left_pane(label), timeout)

    def wait_for(self, label: str, timeout: float = 30.0) -> tuple[int, int]:
        return self._wait(lambda: self.find(label), timeout)

    def wait_for_token(self, token: str, timeout: float = 30.0) -> tuple[int, int]:
        return self._wait(lambda: self.find_token(token), timeout)

    @staticmethod
    def _wait(check, timeout: float) -> tuple[int, int]:
        deadline = time.monotonic() + timeout
        last: Exception | None = None
        while time.monotonic() < deadline:
            try:
                return check()
            except OwnerUiError as exc:
                last = exc
                time.sleep(0.5)
        raise last or OwnerUiError("bounded UI state did not appear")

    # ── rail tooltip identification ──────────────────────────────────
    def _rail_icon_centers(self, max_center: int = 600) -> list[int]:
        """Window-relative centres of visible navigation-rail glyph rows."""
        from PIL import Image

        png, (origin_x, origin_y, width, height) = self.capture()
        image = Image.open(io.BytesIO(png)).convert("L")
        pixels = image.load()
        centers, run = [], []
        for row in range(height):
            values = [pixels[origin_x + column, origin_y + row] for column in range(16, 46)]
            if max(values) - min(values) > 60:
                run.append(row)
            elif run:
                if 10 <= run[-1] - run[0] + 1 <= 30 and (run[0] + run[-1]) // 2 <= max_center:
                    centers.append((run[0] + run[-1]) // 2)
                run = []
        if run and 10 <= run[-1] - run[0] + 1 <= 30 and (run[0] + run[-1]) // 2 <= max_center:
            centers.append((run[0] + run[-1]) // 2)
        return centers

    def _move(self, x: int, y: int) -> None:
        _, (origin_x, origin_y, width, height) = self.geometry()
        if not (0 <= x < width and 0 <= y < height):
            raise OwnerUiError("refusing to move outside the owned window")
        _run(["xdotool", "mousemove", str(origin_x + x), str(origin_y + y)],
             self.env, self.timeout)

    def click_rail_tooltip(self, label: str, timeout: float = 30.0) -> tuple[int, int]:
        """Click the rail control whose own tooltip renders ``label``.

        Candidate rows come from the live capture; each candidate is accepted
        only after its tooltip text is uniquely read back near that glyph.
        """
        wanted = {label.casefold(), label.upper().casefold()}
        deadline = time.monotonic() + timeout
        rail_x = 31
        while time.monotonic() < deadline:
            for center in self._rail_icon_centers():
                self._move(rail_x, center)
                time.sleep(1.6)
                for candidate in wanted:
                    try:
                        self._locate(lambda tsv: locate_label(tsv, candidate), candidate,
                                     offset=(0, center - 14), size=(150, 130), scales=(4.0,))
                    except OwnerUiError:
                        continue
                    self.click(rail_x, center)
                    return rail_x, center
        raise OwnerUiError("navigation control tooltip did not render the label")

    # ── input ────────────────────────────────────────────────────────
    def click(self, x: int, y: int) -> None:
        window, (origin_x, origin_y, width, height) = self.geometry()
        if not (0 <= x < width and 0 <= y < height):
            raise OwnerUiError("refusing to click outside the owned window")
        _run(["xdotool", "windowactivate", "--sync", window], self.env, self.timeout)
        _run(["xdotool", "mousemove", str(origin_x + x), str(origin_y + y),
              "click", "1"], self.env, self.timeout)

    def click_label(self, label: str) -> tuple[int, int]:
        point = self.find(label)
        self.click(*point)
        return point

    def click_box(self, box: tuple[int, int, int, int]) -> tuple[int, int]:
        """Click the centre of an already-verified box."""
        point = self._box_center(box)
        self.click(*point)
        return point

    def click_token(self, token: str) -> tuple[int, int]:
        point = self.find_token(token)
        self.click(*point)
        return point

    def click_right_of(self, anchor: str, label: str, *, threshold: int | None = None) -> tuple[int, int]:
        point = self.find_right_of(anchor, label, threshold=threshold)
        self.click(*point)
        return point

    def click_right_of_box(self, box: tuple[int, int, int, int], label: str,
                           *, threshold: int | None = None) -> tuple[int, int]:
        point = self.find_right_of_box(box, label, threshold=threshold)
        self.click(*point)
        return point

    def click_dialog_action(self, label: str, *, threshold: int | None = None) -> tuple[int, int]:
        """Click a dialog action that sits on the same row as ``Cancel``."""
        return self.click_right_of("Cancel", label, threshold=threshold)

    def type_text(self, text: str) -> None:
        """Type into the focused control without putting the value in argv.

        The value travels through a 0600 file inside the disposable run root,
        because the installed xdotool predates reliable stdin input; the file is
        always removed, and the value is never printed or logged.
        """
        if not text or len(text) > 4096:
            raise OwnerUiError("bounded text input invalid")
        window, _ = self.geometry()
        handle, path = tempfile.mkstemp(prefix="brt057-type-", suffix=".txt")
        try:
            with os.fdopen(handle, "w", encoding="utf-8") as stream:
                stream.write(text)
            os.chmod(path, 0o600)
            _run(["xdotool", "windowactivate", "--sync", window], self.env, self.timeout)
            time.sleep(FOCUS_SETTLE_SECONDS)
            _run(["xdotool", "type", "--clearmodifiers", "--delay", str(TYPING_DELAY_MS),
                  "--file", path], self.env, INPUT_TIMEOUT, require_success=True)
        finally:
            try:
                os.unlink(path)
            except OSError:
                pass

    def press_key(self, key: str) -> None:
        if not key or len(key) > 32:
            raise OwnerUiError("bounded key input invalid")
        window, _ = self.geometry()
        _run(["xdotool", "windowactivate", "--sync", window], self.env, self.timeout)
        _run(["xdotool", "key", "--clearmodifiers", key], self.env, self.timeout)

    # ── clipboard ────────────────────────────────────────────────────
    def clipboard(self) -> str:
        """Read the owner display clipboard in memory (never printed)."""
        script = (
            "import tkinter,sys\n"
            "root=tkinter.Tk();root.withdraw()\n"
            "try:\n"
            "    value=root.clipboard_get()\n"
            "except Exception:\n"
            "    value=''\n"
            "sys.stdout.write(value)\n"
        )
        completed = _run([os.environ.get("PYTHON", "python3"), "-c", script],
                         self.env, CLIPBOARD_TIMEOUT)
        value = completed.stdout.decode("utf-8", "replace")
        if len(value) > 1_100_000:
            raise OwnerUiError("bounded clipboard value is too large")
        return value
