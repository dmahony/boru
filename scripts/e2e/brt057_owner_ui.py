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
# One Iced rebuild per typed character: settle before the next re-focus.
CHAR_SETTLE_SECONDS = 0.25
# Iced drops the first keystrokes that arrive before it handles the focus event.
FOCUS_SETTLE_SECONDS = 0.6
# Filled primary/danger controls paint light labels on a saturated fill, so
# they are read luminance-inverted.
FILLED_TEXT_THRESHOLD = 210
# A control's own label is read as one magnified single-word pass.
LABEL_SCALES = (6.0,)
# Fill runs separated by this many rows still belong to one control.
MERGE_ROW_GAP = 6
BAND_HEIGHT = 224
BAND_OVERLAP = 64
# A footer band clipped tight to the action text makes Tesseract stretch the
# word boxes over the button's focus ring and lowers confidence; a small
# vertical margin keeps the control's own glyph boxes readable.
DIALOG_BAND_PAD = 24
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


# Small contact labels render the peer's 5-byte short public key in hex. At
# that size OCR regularly substitutes one visually similar glyph ("l" for
# "1"), so a keyed match compares against the recipient's own 40-bit key
# prefix instead of relaxing uniqueness or position checks.
KEYED_LABEL_MIN_CONFIDENCE = 40.0
_HEX_CONFUSIONS = {
    "0": {"o"},
    "1": {"l", "i", "|", "!"},
    "2": {"z"},
    "5": {"s"},
    "6": {"b", "g"},
    "7": {"t"},
    "8": {"b"},
    "9": {"g", "q"},
}


def keyed_hex_match(text: str, expected: str) -> bool:
    """True when ``text`` is the hex ``expected`` up to OCR glyph confusions."""
    token = "".join(ch for ch in text.casefold() if ch.isalnum())
    if len(token) != len(expected):
        return False
    for got, want in zip(token, expected):
        if got == want or got in _HEX_CONFUSIONS.get(want, ()):
            continue
        return False
    return True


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
        # Window-relative point of the last verified click (the caret owner).
        self.focus_point: tuple[int, int] | None = None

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
                    psm: str = "11",
                    threshold: int | None = None) -> tuple[int, int, int, int]:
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
                                         height, attempt, psm, threshold)
            except OwnerUiError:
                continue
        raise OwnerUiError("label is absent or not unique in the owned window")

    def _match_bands(self, png: bytes, origin: tuple[int, int], finder, left_edge: int,
                     top_edge: int, right_edge: int, bottom_edge: int, width: int,
                     height: int, scales: Iterable[float],
                     psm: str,
                     threshold: int | None = None) -> tuple[int, int, int, int]:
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
            for result in ocr_word_boxes(png, crop, scales, psm, threshold):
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

    def find_box(self, label: str, *, threshold: int | None = None) -> tuple[int, int, int, int]:
        """Verified box of a label or correlation token (fail-closed).

        ``threshold`` reads luminance-inverted text, which is how filled
        primary/danger buttons render their light labels.
        """
        return self.find_box_region(label, threshold=threshold)

    def find_box_region(self, label: str, *, offset: tuple[int, int] = (0, 0),
                        size: tuple[int, int] | None = None,
                        threshold: int | None = None) -> tuple[int, int, int, int]:
        """Find one visible label/token only inside a bounded window region."""
        try:
            return self._locate_box(lambda tsv: locate_label(tsv, label), offset=offset,
                                    size=size, threshold=threshold)
        except OwnerUiError:
            return self._locate_box(lambda tsv: locate_token(tsv, label), offset=offset,
                                    size=size, threshold=threshold)

    def find_right_of(self, anchor: str, label: str, *, pads: tuple[int, ...] = (12, 16, 22),
                      threshold: int | None = None) -> tuple[int, int]:
        """Locate a control rendered on the same row to the right of ``anchor``.

        The candidate strips are derived from the already-verified anchor box, so
        this is a bounded screenshot of one row rather than a guessed
        coordinate; the target must still be a unique high-confidence label
        match. Row height is tried tightly first so a neighbouring text line is
        never merged into the same OCR line.
        """
        return self.find_right_of_box(self.find_box(anchor, threshold=threshold), label, pads=pads,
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
        point = self.find_left_of_box(self.find_box(anchor, threshold=threshold), label,
                                      threshold=threshold)
        self.click(*point)
        return point

    def click_left_of_box(self, box: tuple[int, int, int, int], label: str,
                          *, threshold: int | None = None) -> tuple[int, int]:
        """Click a control left of an already-verified box on the same row."""
        point = self.find_left_of_box(box, label, threshold=threshold)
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

    def find_field_value(self, label_box: tuple[int, int, int, int], token: str,
                         *, scales: tuple[float, ...] = (4.0, 2.0),
                         psm: str = "7") -> tuple[int, int, int, int]:
        """Locate a typed value in the bounded field row under a verified label.

        A text input renders its value directly below its own field label, so
        the row is bounded from that already-verified label box. The band is
        read in narrow horizontal chunks (a whole-window strip lets Tesseract's
        layout analysis split the value), and the value must still be one
        unique high-confidence token match across every chunk and scale.
        """
        _, (origin_x, origin_y, width, height) = self.geometry()
        top = min(height, label_box[3] + 4)
        label_height = max(1, label_box[3] - label_box[1])
        band = max(34, min(48, label_height * 3))
        bottom = min(height, top + band)
        if bottom - top < 16:
            raise OwnerUiError("field is absent below the anchor")
        png, _ = self.capture()
        found: list[tuple[int, int, int, int]] = []
        problem: Exception | None = None
        chunk_width, stride = 420, 380
        offset = 0
        while offset < width:
            chunk = min(chunk_width, width - offset)
            crop = [origin_x + offset, origin_y + top, chunk, bottom - top]
            for result in ocr_word_boxes(png, crop, scales, psm):
                scale = float(result.get("scale") or 1.0)
                if scale <= 0:
                    raise OwnerUiError("bounded OCR scale invalid")
                try:
                    hit = locate_token(result.get("tsv") or "", token)
                except OwnerUiError as exc:
                    problem = exc
                    continue
                window_box = (int(offset + hit[0] / scale), int(top + hit[1] / scale),
                              int(offset + hit[2] / scale), int(top + hit[3] / scale))
                if not (0 <= window_box[0] and window_box[2] <= width
                        and top <= window_box[1] and window_box[3] <= height):
                    continue
                center = ((window_box[0] + window_box[2]) // 2,
                          (window_box[1] + window_box[3]) // 2)
                if any(abs(center[0] - ((other[0] + other[2]) // 2)) < MERGE_DISTANCE
                       and abs(center[1] - ((other[1] + other[3]) // 2)) < MERGE_DISTANCE
                       for other in found):
                    continue
                found.append(window_box)
            if offset + chunk >= width:
                break
            offset += stride
        if len(found) != 1:
            raise problem or OwnerUiError("field value is absent or not unique")
        return found[0]

    def wait_field_value(self, label_box: tuple[int, int, int, int], token: str,
                         timeout: float = 30.0) -> tuple[int, int]:
        """Wait until the field under ``label_box`` renders exactly ``token``."""
        box = self._wait(lambda: self.find_field_value(label_box, token), timeout)
        return self._box_center(box)

    def find_keyed_label(self, expected: str, *, offset: tuple[int, int] = (0, 0),
                         size: tuple[int, int] | None = None,
                         scales: tuple[float, ...] = (4.0, 3.0),
                         psms: tuple[str, ...] = ("11", "6"),
                         thresholds: tuple[int | None, ...] = (None, FILLED_TEXT_THRESHOLD),
                         ) -> tuple[int, int, int, int]:
        """Locate one rendered short public-key label anchored to ``expected``.

        The expected value is the peer's own 10-hex short key, so a match is a
        40-bit correlation rather than a generic label lookup. Absent,
        duplicated or below-floor candidates still fail closed, and the region
        is scanned in bounded chunks so Tesseract keeps the row intact. A
        light-on-dark theme renders small contact labels that OCR reads with
        low confidence until luminance is inverted, so the bounded region is
        also read with the documented threshold pass; every pass keeps the same
        uniqueness and confidence floor.
        """
        expected = expected.casefold()
        if not 5 <= len(expected) <= 16 or any(ch not in "0123456789abcdef" for ch in expected):
            raise OwnerUiError("keyed label anchor is invalid")
        _, (origin_x, origin_y, width, height) = self.geometry()
        left = max(0, offset[0])
        top = max(0, offset[1])
        region_width = width - left if size is None else min(int(size[0]), width - left)
        region_height = height - top if size is None else min(int(size[1]), height - top)
        if region_width <= 0 or region_height <= 0:
            raise OwnerUiError("bounded OCR region is empty")
        right_edge = left + region_width
        png, _ = self.capture()
        problem: Exception | None = None
        for threshold in thresholds:
            for psm in psms:
                found: list[tuple[int, int, int, int]] = []
                chunk_width, stride = 420, 380
                x = left
                while x < right_edge:
                    chunk = min(chunk_width, right_edge - x)
                    crop = [origin_x + x, origin_y + top, chunk, region_height]
                    for result in ocr_word_boxes(png, crop, scales, psm, threshold):
                        scale = float(result.get("scale") or 1.0)
                        if scale <= 0:
                            raise OwnerUiError("bounded OCR scale invalid")
                        for row in csv.DictReader(io.StringIO(result.get("tsv") or ""),
                                                  delimiter="\t", quoting=csv.QUOTE_NONE):
                            if row.get("level") != "5" or not (row.get("text") or "").strip():
                                continue
                            try:
                                confidence = float(row.get("conf") or 0)
                            except ValueError:
                                continue
                            if confidence < KEYED_LABEL_MIN_CONFIDENCE:
                                problem = problem or OwnerUiError("keyed label is not high confidence")
                                continue
                            if not keyed_hex_match(row["text"], expected):
                                continue
                            box = (int(x + int(row["left"]) / scale),
                                   int(top + int(row["top"]) / scale),
                                   int(x + (int(row["left"]) + int(row["width"])) / scale),
                                   int(top + (int(row["top"]) + int(row["height"])) / scale))
                            if not (left <= box[0] and box[2] <= width
                                    and top <= box[1] and box[3] <= height):
                                continue
                            center = self._box_center(box)
                            if any(abs(center[0] - self._box_center(other)[0]) < MERGE_DISTANCE
                                   and abs(center[1] - self._box_center(other)[1]) < MERGE_DISTANCE
                                   for other in found):
                                continue
                            found.append(box)
                    if x + chunk >= right_edge:
                        break
                    x += stride
                if len(found) == 1:
                    return found[0]
                if len(found) > 1:
                    raise OwnerUiError("keyed label is absent or not unique")
        raise problem or OwnerUiError("keyed label is absent or not unique")

    def wait_keyed_label(self, expected: str, *, offset: tuple[int, int] = (0, 0),
                         size: tuple[int, int] | None = None,
                         timeout: float = 30.0) -> tuple[int, int, int, int]:
        """Wait until the keyed short label renders uniquely in the region."""
        return self._wait(lambda: self.find_keyed_label(expected, offset=offset, size=size),
                          timeout)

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
    def _wait(check, timeout: float):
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

    # ── filled controls ─────────────────────────────────────────────
    @staticmethod
    def _filled_predicate(kind: str):
        if kind == "green":
            return lambda r, g, b: g > 100 and g - r > 40 and g - b > 30
        if kind == "red":
            return lambda r, g, b: r > 140 and r - g > 80 and r - b > 80
        raise OwnerUiError("unknown filled-control kind")

    def words(self, *, offset: tuple[int, int] = (0, 0),
              size: tuple[int, int] | None = None,
              scales: Iterable[float] = FOCUSED_SCALES, psm: str = "7",
              threshold: int | None = None) -> list[dict]:
        """Word boxes from one bounded window-relative region.

        Returns ``{"text", "box"}`` with window-relative boxes for every word
        read above the shared confidence floor. Nothing is clicked here: the
        caller must still require a unique match before acting.
        """
        _, (origin_x, origin_y, width, height) = self.geometry()
        left = max(0, offset[0])
        top = max(0, offset[1])
        region_width = width - left if size is None else min(int(size[0]), width - left)
        region_height = height - top if size is None else min(int(size[1]), height - top)
        if region_width <= 0 or region_height <= 0:
            raise OwnerUiError("bounded OCR region is empty")
        png, _ = self.capture()
        crop = [origin_x + left, origin_y + top, region_width, region_height]
        found: list[dict] = []
        for result in ocr_word_boxes(png, crop, scales, psm, threshold):
            scale = float(result.get("scale") or 1.0)
            if scale <= 0:
                raise OwnerUiError("bounded OCR scale invalid")
            for line in (result.get("tsv") or "").splitlines()[1:]:
                parts = line.split("\t")
                if len(parts) != 12 or not parts[11].strip():
                    continue
                try:
                    confidence = float(parts[10])
                except ValueError:
                    continue
                if confidence < MIN_CONFIDENCE:
                    continue
                box = (int(left + int(parts[6]) / scale), int(top + int(parts[7]) / scale),
                       int(left + (int(parts[6]) + int(parts[8])) / scale),
                       int(top + (int(parts[7]) + int(parts[9])) / scale))
                found.append({"text": parts[11].strip(), "box": box, "confidence": confidence})
        return found

    def click_row_toggle(self, label_box: tuple[int, int, int, int], *,
                         reach: int = 200) -> tuple[int, int]:
        """Click the checkbox rendered on the same row as a verified label.

        Peer rows put their toggle at the row's trailing edge. The band around
        the verified label is scanned for exactly one compact non-background
        block to the right of the text; anything else is a failure rather than a
        guessed click. The detected control's own pixels must change, which is
        how the caller confirms the control reacted (the centre pixel alone can
        stay near-white when a checkmark draws over the fill).
        """
        from PIL import Image

        png, (origin_x, origin_y, width, height) = self.capture()
        image = Image.open(io.BytesIO(png)).convert("RGB")
        center_y = (label_box[1] + label_box[3]) // 2
        top = max(0, center_y - 9)
        bottom = min(height, center_y + 9)
        right_limit = min(width, label_box[2] + reach)
        if right_limit - label_box[2] < 8 or bottom - top < 4:
            raise OwnerUiError("no bounded region right of the label")
        region = image.crop((origin_x + label_box[2] + 2, origin_y + top,
                             origin_x + right_limit, origin_y + bottom))
        pixels = region.load()
        region_width, region_height = region.size
        counts = []
        for column in range(region_width):
            counts.append(sum(1 for row in range(region_height)
                              if pixels[column, row] != pixels[0, 0]))
        runs: list[tuple[int, int]] = []
        column = 0
        while column < region_width:
            if counts[column] == 0:
                column += 1
                continue
            start = column
            while column < region_width and counts[column] > 0:
                column += 1
            runs.append((start, column))
        boxes = [(start, end) for start, end in runs if 10 <= end - start <= 26]
        if len(boxes) != 1:
            raise OwnerUiError("row toggle is absent or not unique")
        start, end = boxes[0]
        point = (label_box[2] + 2 + start + (end - start) // 2, center_y)
        patch_left = label_box[2] + 2 + start
        patch_right = label_box[2] + 2 + end
        patch_top = max(0, center_y - 6)
        patch_bottom = min(height, center_y + 6)

        def patch_pixels(frame, frame_x: int, frame_y: int) -> list[tuple[int, int, int]]:
            return [frame.getpixel((frame_x + x, frame_y + y))
                    for y in range(patch_top, patch_bottom)
                    for x in range(patch_left, patch_right)]

        before = patch_pixels(image, origin_x, origin_y)
        self.click(*point)
        png_after, (after_x, after_y, _w, _h) = self.capture()
        after_image = Image.open(io.BytesIO(png_after)).convert("RGB")
        after = patch_pixels(after_image, after_x, after_y)
        if (len(before) != len(after) or not before or max(
                sum(abs(a - b) for a, b in zip(old, new))
                for old, new in zip(before, after)) < 60):
            raise OwnerUiError("row toggle did not change state")
        return point

    def filled_rectangles(self, *, offset: tuple[int, int] = (0, 0),
                          size: tuple[int, int] | None = None, kind: str = "green",
                          min_size: tuple[int, int] = (40, 18),
                          max_size: tuple[int, int] = (320, 64)) -> list[tuple[int, int, int, int]]:
        """Window-relative rectangles of solid filled buttons in one region.

        Filled primary/danger controls are the only saturated solid blocks in
        this UI, so their geometry can be bounded exactly before any label is
        read. Horizontal runs of the fill colour are merged across rows (a
        button's own light label breaks a row into shorter runs), which keeps
        the result geometric instead of guessed. Returns window-relative boxes;
        ambiguity is the caller's problem.
        """
        from PIL import Image

        predicate = self._filled_predicate(kind)
        png, (origin_x, origin_y, width, height) = self.capture()
        image = Image.open(io.BytesIO(png)).convert("RGB")
        left = max(0, offset[0])
        top = max(0, offset[1])
        region_width = width - left if size is None else min(int(size[0]), width - left)
        region_height = height - top if size is None else min(int(size[1]), height - top)
        if region_width <= 0 or region_height <= 0:
            raise OwnerUiError("bounded fill region is empty")
        region = image.crop((origin_x + left, origin_y + top,
                             origin_x + left + region_width, origin_y + top + region_height))
        pixels = region.load()
        min_width, min_height = min_size
        max_width, max_height = max_size
        # Each entry: [x0, x1, y0, y1] of one growing horizontal band.
        blocks: list[list[int]] = []
        for row in range(region_height):
            runs: list[tuple[int, int]] = []
            column = 0
            while column < region_width:
                if not predicate(*pixels[column, row]):
                    column += 1
                    continue
                start = column
                while column < region_width and predicate(*pixels[column, row]):
                    column += 1
                runs.append((start, column))
            for start, end in runs:
                for block in blocks:
                    if row - block[3] > MERGE_ROW_GAP:
                        continue
                    overlap = min(end, block[1]) - max(start, block[0])
                    if overlap >= 0.6 * min(end - start, block[1] - block[0]):
                        block[0] = min(block[0], start)
                        block[1] = max(block[1], end)
                        block[3] = row
                        break
                else:
                    blocks.append([start, end, row, row])
        rectangles: list[tuple[int, int, int, int]] = []
        for x0, x1, y0, y1 in blocks:
            if not (min_width <= x1 - x0 <= max_width and min_height <= y1 - y0 + 1 <= max_height):
                continue
            rectangles.append((left + x0, top + y0, left + x1, top + y1 + 1))
        return rectangles

    def read_rect_label(self, rectangle: tuple[int, int, int, int], *,
                        threshold: int | None = FILLED_TEXT_THRESHOLD,
                        expected: str | None = None) -> str:
        """Read one control's own label, requiring exactly one legible word.

        Thresholded filled controls defeat Tesseract's confidence model (a clean
        read can report 0.0), so the check is structural: exactly one word of at
        least three characters may be read inside the control, and when
        ``expected`` is given it must match that word case-insensitively.
        """
        png, (origin_x, origin_y, _width, _height) = self.capture()
        crop = [origin_x + max(0, rectangle[0]), origin_y + max(0, rectangle[1]),
                max(1, rectangle[2] - rectangle[0]), max(1, rectangle[3] - rectangle[1])]
        hits: list[str] = []
        for result in ocr_word_boxes(png, crop, LABEL_SCALES, "8", threshold):
            for line in (result.get("tsv") or "").splitlines()[1:]:
                parts = line.split("\t")
                if len(parts) != 12 or not parts[11].strip():
                    continue
                word = parts[11].strip()
                if len(word) >= 3:
                    hits.append(word)
        if len(hits) != 1:
            raise OwnerUiError("control label is absent or not unique")
        if expected is not None and hits[0].casefold() != expected.casefold():
            raise OwnerUiError("control label does not match the expected action")
        return hits[0]

    # ── input ────────────────────────────────────────────────────────
    def click(self, x: int, y: int) -> None:
        window, (origin_x, origin_y, width, height) = self.geometry()
        if not (0 <= x < width and 0 <= y < height):
            raise OwnerUiError("refusing to click outside the owned window")
        _run(["xdotool", "windowactivate", "--sync", window], self.env, self.timeout)
        _run(["xdotool", "mousemove", str(origin_x + x), str(origin_y + y),
              "click", "1"], self.env, self.timeout)
        # The last click is the control that owns the caret; bounded text entry
        # re-focuses exactly this point before every character.
        self.focus_point = (x, y)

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

    def click_dialog_action_band(self, label: str, *, anchor: str = "Cancel",
                                 threshold: int | None = None) -> tuple[int, int]:
        """Click a dialog action found in the footer band beside ``anchor``.

        Light-surface dialog buttons do not survive luminance inversion, and
        a strip starting exactly at the anchor's right edge can fall below the
        confidence floor on a one-pixel crop shift. The footer row is read as
        one bounded band from just left of the verified anchor to the window
        edge, and the action label must still match uniquely at high
        confidence.
        """
        box = self.find_box(anchor, threshold=threshold)
        _, (origin_x, origin_y, width, height) = self.geometry()
        top = max(0, box[1] - DIALOG_BAND_PAD)
        bottom = min(height, box[3] + DIALOG_BAND_PAD)
        left = max(0, box[0] - 190)
        if width - left < 8 or bottom - top < 8:
            raise OwnerUiError("label is absent right of the anchor")
        png, _ = self.capture()
        problem: Exception | None = None
        for scale in (2.0, 3.0):
            crop = [origin_x + left, origin_y + top, width - left, bottom - top]
            for result in ocr_word_boxes(png, crop, (scale,), "6", threshold):
                s = float(result.get("scale") or 1.0)
                if s <= 0:
                    raise OwnerUiError("bounded OCR scale invalid")
                try:
                    hit = locate_label(result.get("tsv") or "", label)
                except OwnerUiError as exc:
                    problem = exc
                    continue
                window_box = (int(left + hit[0] / s), int(top + hit[1] / s),
                              int(left + hit[2] / s), int(top + hit[3] / s))
                center = self._box_center(window_box)
                if not (0 <= center[0] < width and 0 <= center[1] < height):
                    continue
                if center[0] <= box[2]:
                    continue
                self.click(*center)
                return center
        raise problem or OwnerUiError("label is absent right of the anchor")

    def type_text(self, text: str) -> None:
        """Type into the control that owns the caret, one character at a time.

        Iced rebuilds the input on every ``on_input`` message and the widget
        drops keyboard focus, so a single ``xdotool type`` burst lands only the
        first character. Each character is therefore typed only after
        re-focusing the verified control and moving the caret to the end of its
        current value. The value itself travels through a 0600 file inside the
        disposable run root — it is never passed in argv, printed or logged.
        """
        if not text or len(text) > 4096:
            raise OwnerUiError("bounded text input invalid")
        point = self.focus_point
        if point is None:
            raise OwnerUiError("no verified control is focused for text entry")
        window, (origin_x, origin_y, _width, _height) = self.geometry()
        handle, path = tempfile.mkstemp(prefix="brt057-type-", suffix=".txt")
        os.close(handle)
        try:
            for character in text:
                with open(path, "w", encoding="utf-8") as stream:
                    stream.write(character)
                os.chmod(path, 0o600)
                _run(["xdotool", "windowactivate", "--sync", window,
                      "mousemove", str(origin_x + point[0]), str(origin_y + point[1]),
                      "click", "1"], self.env, INPUT_TIMEOUT, require_success=True)
                _run(["xdotool", "key", "--clearmodifiers", "End"], self.env,
                     INPUT_TIMEOUT, require_success=True)
                _run(["xdotool", "type", "--clearmodifiers", "--delay", "0",
                      "--file", path], self.env, INPUT_TIMEOUT, require_success=True)
                time.sleep(CHAR_SETTLE_SECONDS)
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
