import io
import pathlib
import unittest
from unittest import mock

from scripts.e2e import brt057_owner_ui as ui


def tsv(*lines):
    """Build a minimal Tesseract TSV (level 5 words) from (text, left, top, conf) rows.

    A row whose text contains spaces is emitted as consecutive words so label
    matching sees the same word sequence Tesseract would produce.
    """
    header = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n"
    body = []
    for index, line in enumerate(lines):
        for text, left, top, conf in line:
            cursor = left
            for word_index, word in enumerate(text.split()):
                width = max(1, len(word) * 8)
                body.append(
                    f"5\t1\t1\t1\t{index + 1}\t{word_index + 1}\t{cursor}\t{top}\t"
                    f"{width}\t12\t{conf}\t{word}\n")
                cursor += width + 8
    return header + "".join(body)


class OcrBridgeContractTests(unittest.TestCase):
    """The adapter's own OCR contract must be accepted by the bridge."""

    def test_bridge_accepts_the_single_word_label_pass(self):
        import importlib

        bridge = importlib.import_module("scripts.e2e.brt057_ocr_bridge")
        self.assertGreaterEqual(bridge.MAX_SCALE, max(ui.LABEL_SCALES))
        source = pathlib.Path(bridge.__file__).read_text()
        self.assertIn('"8"', source)

    def test_local_ocr_accepts_the_label_scales_and_mode(self):
        from PIL import Image

        buffer = io.BytesIO()
        Image.new("RGB", (20, 20), (255, 255, 255)).save(buffer, format="PNG")
        with mock.patch.object(ui.subprocess, "run") as run:
            run.return_value = mock.Mock(returncode=0, stdout=b"tsv")
            results = ui._ocr_local(buffer.getvalue(), [0, 0, 10, 10], ui.LABEL_SCALES, "8")
        self.assertEqual(results[0]["scale"], ui.LABEL_SCALES[0])
        self.assertEqual(run.call_args[0][0][-3:], ["--psm", "8", "tsv"])


class MatchingTests(unittest.TestCase):
    def test_label_requires_unique_high_confidence_match(self):
        text = tsv([("Send", 100, 50, 96.0)])
        self.assertEqual(ui.locate_label(text, "Send"), (100, 50, 132, 62))

    def test_label_absent_fails_closed(self):
        with self.assertRaises(ui.OwnerUiError):
            ui.locate_label(tsv([("Send", 10, 10, 99.0)]), "Accept")

    def test_ambiguous_label_fails_closed(self):
        text = tsv([("Create Group", 10, 10, 99.0)], [("Create Group", 10, 400, 99.0)])
        with self.assertRaises(ui.OwnerUiError):
            ui.locate_label(text, "Create Group")

    def test_low_confidence_label_fails_closed(self):
        with self.assertRaises(ui.OwnerUiError):
            ui.locate_label(tsv([("Send", 10, 10, 40.0)]), "Send")

    def test_token_matches_multi_word_control_with_punctuation(self):
        text = tsv([("Peer", 20, 40, 95.0), ("public", 60, 40, 95.0),
                    ("key...", 120, 40, 95.0)])
        self.assertEqual(ui.locate_token(text, "peerpublickey"), (20, 40, 120 + 48, 52))

    def test_token_absent_or_repeated_fails_closed(self):
        with self.assertRaises(ui.OwnerUiError):
            ui.locate_token(tsv([("Group", 10, 10, 99.0)]), "brt057recipient")
        repeated = tsv([("brt057recipient", 5, 10, 99.0)], [("brt057recipient", 5, 300, 99.0)])
        with self.assertRaises(ui.OwnerUiError):
            ui.locate_token(repeated, "brt057recipient")

    def test_token_requires_bounded_length(self):
        with self.assertRaises(ui.OwnerUiError):
            ui.locate_token(tsv([("abc", 1, 1, 99.0)]), "abc")


class WindowTests(unittest.TestCase):
    RECT = (100, 50, 400, 300)

    def setUp(self):
        self.window = ui.OwnerWindow(":321", 4242, timeout=1)
        self.captured = (b"\x89PNG\r\n\x1a\nfake", self.RECT)

    def test_find_maps_scaled_band_coordinates_to_window_relative(self):
        rows = tsv([("New Chat", 200, 60, 99.0)])  # 2.0x scaled band coordinates

        def fake_ocr(png, crop, scales, psm, threshold=None):
            inside = crop[1] == 50  # first band starts at the window origin
            return [{"scale": 2.0, "tsv": rows if inside else ""}]

        with mock.patch.object(self.window, "capture", return_value=self.captured), \
             mock.patch.object(self.window, "geometry", return_value=("1", self.RECT)), \
             mock.patch.object(ui, "ocr_word_boxes", side_effect=fake_ocr):
            self.assertEqual(self.window.find("New Chat"), (116, 33))

    def test_find_scopes_to_requested_sub_rectangle(self):
        rows = tsv([("Groups", 0, 160, 99.0)])

        def fake_ocr(png, crop, scales, psm, threshold=None):
            return [{"scale": 4.0, "tsv": rows if crop[1] == 116 else ""}]

        with mock.patch.object(self.window, "capture", return_value=self.captured), \
             mock.patch.object(self.window, "geometry", return_value=("1", self.RECT)), \
             mock.patch.object(ui, "ocr_word_boxes", side_effect=fake_ocr) as ocr:
            point = self.window._locate(lambda text: ui.locate_label(text, "Groups"), "Groups",
                                        offset=(0, 90), size=(150, 130), scales=(4.0,))
        self.assertEqual(point, (6, 107))
        self.assertEqual(ocr.call_args[0][1], [100, 116, 150, 178])

    def test_find_box_region_scopes_label_to_bounded_dialog_band(self):
        with mock.patch.object(self.window, "_locate_box", return_value=(120, 180, 180, 192)) as locate:
            box = self.window.find_box_region("Group Name", offset=(0, 150), size=(300, 60))
        self.assertEqual(box, (120, 180, 180, 192))
        self.assertEqual(locate.call_args.kwargs["offset"], (0, 150))
        self.assertEqual(locate.call_args.kwargs["size"], (300, 60))

    def test_find_rejects_label_outside_owned_window(self):
        rows = tsv([("Send", 4000, 4000, 99.0)])
        with mock.patch.object(self.window, "capture", return_value=self.captured), \
             mock.patch.object(self.window, "geometry", return_value=("1", self.RECT)), \
             mock.patch.object(ui, "ocr_word_boxes", return_value=[{"scale": 1.0, "tsv": rows}]):
            with self.assertRaises(ui.OwnerUiError):
                self.window.find("Send")

    def test_find_right_of_scopes_to_the_anchor_row(self):
        anchor = (10, 100, 210, 112)  # verified input/placeholder box
        rows = tsv([("Send", 60, 10, 97.0)])  # 3.0x coordinates inside the strip

        def fake_ocr(png, crop, scales, psm, threshold=None):
            return [{"scale": 3.0, "tsv": rows}]

        with mock.patch.object(self.window, "capture", return_value=self.captured), \
             mock.patch.object(self.window, "geometry", return_value=("1", self.RECT)), \
             mock.patch.object(self.window, "find_box", return_value=anchor), \
             mock.patch.object(ui, "ocr_word_boxes", side_effect=fake_ocr) as ocr:
            point = self.window.find_right_of("peerpublickey", "Send")
        # strip starts just right of the anchor and spans the anchor row
        self.assertEqual(ocr.call_args[0][1], [100 + 214, 50 + 94, 400 - 214, 24])
        self.assertEqual(point, (239, 99))

    def test_dialog_action_is_scoped_to_the_cancel_row(self):
        with mock.patch.object(self.window, "find_right_of",
                               return_value=(300, 400)) as lookup, \
             mock.patch.object(self.window, "click") as click:
            self.assertEqual(self.window.click_dialog_action("Create Group"), (300, 400))
        lookup.assert_called_once_with("Cancel", "Create Group", threshold=None)
        click.assert_called_once_with(300, 400)

    def test_click_refuses_points_outside_owned_window(self):
        with mock.patch.object(self.window, "geometry", return_value=("123", (0, 0, 100, 100))), \
             mock.patch.object(ui, "_run") as run:
            with self.assertRaises(ui.OwnerUiError):
                self.window.click(500, 10)
        run.assert_not_called()

    def test_typed_value_is_refocused_per_character_and_never_in_argv(self):
        self.window.focus_point = (40, 20)
        with mock.patch.object(self.window, "geometry", return_value=("123", (5, 7, 100, 100))), \
             mock.patch.object(ui, "_run", return_value=mock.Mock()) as run:
            self.window.type_text("ab")
        commands = [call[0][0] for call in run.call_args_list]
        # One re-focus, one caret-to-end and one bounded type per character.
        self.assertEqual(len(commands), 6)
        self.assertEqual(commands[0][:4], ["xdotool", "windowactivate", "--sync", "123"])
        self.assertIn("45", commands[0])
        self.assertIn("27", commands[0])
        self.assertEqual(commands[1][:3], ["xdotool", "key", "--clearmodifiers"])
        self.assertEqual(commands[1][3], "End")
        self.assertEqual(commands[2][:4], ["xdotool", "type", "--clearmodifiers", "--delay"])
        self.assertIn("--file", commands[2])
        for command in commands:
            self.assertNotIn("ab", " ".join(command).split())

    def test_text_entry_fails_closed_without_a_verified_focus_point(self):
        with mock.patch.object(ui, "_run") as run:
            with self.assertRaises(ui.OwnerUiError):
                self.window.type_text("abc")
        run.assert_not_called()

    def test_click_records_the_focus_point_for_text_entry(self):
        with mock.patch.object(self.window, "geometry", return_value=("123", (0, 0, 100, 100))), \
             mock.patch.object(ui, "_run", return_value=mock.Mock()):
            self.window.click(42, 24)
        self.assertEqual(self.window.focus_point, (42, 24))

    def test_filled_rectangles_bounds_only_solid_button_sized_blocks(self):
        from PIL import Image

        image = Image.new("RGB", (300, 120), (255, 255, 255))
        for x in range(40, 110):
            for y in range(40, 70):
                image.putpixel((x, y), (26, 127, 72))
        # A stray green dot is too small to be a control.
        for x in range(200, 205):
            for y in range(10, 15):
                image.putpixel((x, y), (26, 190, 100))
        buffer = io.BytesIO()
        image.save(buffer, format="PNG")
        with mock.patch.object(self.window, "capture",
                               return_value=(buffer.getvalue(), (0, 0, 300, 120))):
            green = self.window.filled_rectangles(kind="green")
            red = self.window.filled_rectangles(kind="red")
        self.assertEqual(green, [(40, 40, 110, 70)])
        self.assertEqual(red, [])

    def test_read_rect_label_requires_one_confident_word(self):
        accept = tsv([("Accept", 4, 4, 96.0)])
        with mock.patch.object(self.window, "capture", return_value=self.captured), \
             mock.patch.object(ui, "ocr_word_boxes",
                               return_value=[{"scale": 6.0, "tsv": accept}]):
            self.assertEqual(self.window.read_rect_label((100, 50, 170, 80)), "Accept")

    def test_read_rect_label_rejects_missing_or_ambiguous_text(self):
        cases = [
            (tsv([("Accept", 4, 4, 96.0), ("Decline", 300, 4, 96.0)]), None),  # two words
            (tsv([("", 4, 4, 96.0)]), None),                                    # no word
            (tsv([("Decline", 4, 4, 96.0)]), "Accept"),                         # wrong action
        ]
        for text, expected in cases:
            with mock.patch.object(self.window, "capture", return_value=self.captured), \
                 mock.patch.object(ui, "ocr_word_boxes",
                                   return_value=[{"scale": 6.0, "tsv": text}]):
                with self.assertRaises(ui.OwnerUiError):
                    self.window.read_rect_label((100, 50, 170, 80), expected=expected)

    def test_filled_rectangles_rejects_an_unknown_kind(self):
        with self.assertRaises(ui.OwnerUiError):
            self.window.filled_rectangles(kind="blue")

    def test_overlong_or_empty_text_input_is_rejected(self):
        with self.assertRaises(ui.OwnerUiError):
            self.window.type_text("")
        with self.assertRaises(ui.OwnerUiError):
            self.window.type_text("x" * 4097)

    def test_clipboard_is_bounded_and_in_memory(self):
        completed = mock.Mock(stdout=b"boru://invite?ticket=abc")
        with mock.patch.object(ui, "_run", return_value=completed) as run:
            self.assertEqual(self.window.clipboard(), "boru://invite?ticket=abc")
        self.assertNotIn("boru://invite", " ".join(run.call_args[0][0]))

    def test_rail_centers_are_derived_from_the_capture(self):
        from PIL import Image

        image = Image.new("L", (200, 300), 240)
        for top in (50, 100):
            for y in range(top, top + 20):
                for x in range(20, 40):
                    image.putpixel((x, y), 30)
        buffer = io.BytesIO()
        image.save(buffer, format="PNG")
        with mock.patch.object(self.window, "capture",
                               return_value=(buffer.getvalue(), (0, 0, 200, 300))):
            self.assertEqual(self.window._rail_icon_centers(), [59, 109])

    def test_ocr_dispatch_prefers_configured_bridge(self):
        with mock.patch.dict("os.environ", {"BORU_OCR_ENDPOINT": "127.0.0.1:9000"}), \
             mock.patch.object(ui, "_ocr_remote", return_value=[{"scale": 1.0, "tsv": ""}]) as remote, \
             mock.patch.object(ui, "_ocr_local") as local:
            ui.ocr_word_boxes(b"png", [0, 0, 1, 1])
        remote.assert_called_once()
        local.assert_not_called()

    def test_field_value_is_read_from_chunks_under_the_verified_label(self):
        window = ui.OwnerWindow(":321", 4242, timeout=1)
        label = (151, 154, 233, 165)  # verified "Group Name" field label
        rows = tsv([("brt057-membership|", 40, 40, 88.0)])  # 4.0x coordinates

        def fake_ocr(png, crop, scales, psm, threshold=None):
            return [{"scale": 4.0, "tsv": rows if crop[0] == 10 else ""}]

        with mock.patch.object(window, "capture",
                               return_value=(b"\x89PNG\r\n\x1a\nfake", (10, 58, 1024, 768))), \
             mock.patch.object(window, "geometry",
                               return_value=("1", (10, 58, 1024, 768))), \
             mock.patch.object(ui, "ocr_word_boxes", side_effect=fake_ocr) as ocr:
            box = window.find_field_value(label, "brt057-membership")
        # Field row starts just below the label; read in narrow chunks.
        self.assertEqual(ocr.call_args_list[0][0][1], [10, 58 + 169, 420, 34])
        self.assertEqual([call[0][1][0] for call in ocr.call_args_list], [10, 390, 770])
        self.assertEqual([call[0][1][2] for call in ocr.call_args_list], [420, 420, 264])
        self.assertEqual(box, (10, 179, 46, 182))

    def test_field_value_fails_closed_when_absent_ambiguous_or_low_confidence(self):
        window = ui.OwnerWindow(":321", 4242, timeout=1)
        label = (151, 154, 233, 165)
        present = tsv([("brt057-membership|", 40, 40, 88.0)])
        cases = [
            [tsv([("Group", 40, 40, 96.0)])] * 3,                       # absent
            [present, present, ""],                                      # two chunks
            [tsv([("brt057-membership|", 40, 40, 40.0)]), "", ""],       # low confidence
        ]
        for tsvs in cases:
            responses = iter([{"scale": 4.0, "tsv": text} for text in tsvs])
            with mock.patch.object(window, "capture",
                                   return_value=(b"\x89PNG\r\n\x1a\nfake", (10, 58, 1024, 768))), \
                 mock.patch.object(window, "geometry",
                                   return_value=("1", (10, 58, 1024, 768))), \
                 mock.patch.object(ui, "ocr_word_boxes",
                                   side_effect=lambda *a, **k: [next(responses)]):
                with self.assertRaises(ui.OwnerUiError):
                    window.find_field_value(label, "brt057-membership")

    def test_wait_field_value_retries_until_the_value_renders(self):
        window = ui.OwnerWindow(":321", 4242, timeout=1)
        with mock.patch.object(window, "find_field_value",
                               side_effect=[ui.OwnerUiError("absent"),
                                            (10, 179, 46, 182)]) as lookup:
            point = window.wait_field_value((151, 154, 233, 165), "brt057-membership",
                                            timeout=2)
        self.assertEqual(lookup.call_count, 2)
        self.assertEqual(point, (28, 180))

    def test_keyed_hex_match_allows_documented_glyph_confusions_only(self):
        self.assertTrue(ui.keyed_hex_match("af65354afl", "af65354af1"))
        self.assertTrue(ui.keyed_hex_match("af65354af1", "af65354af1"))
        self.assertFalse(ui.keyed_hex_match("af65354af2", "af65354af1"))
        self.assertFalse(ui.keyed_hex_match("af65354af", "af65354af1"))
        self.assertFalse(ui.keyed_hex_match("bf65354af1", "af65354af1"))

    def test_keyed_label_locates_a_misread_short_key_uniquely(self):
        window = ui.OwnerWindow(":321", 4242, timeout=1)
        # 3.0x coordinates in the pane chunk
        rows = tsv([("af65354afl", 450, 75, 69.0)])

        def fake_ocr(png, crop, scales, psm, threshold=None):
            return [{"scale": 3.0, "tsv": rows if psm == "11" and crop[0] == 10 else ""}]

        with mock.patch.object(window, "capture",
                               return_value=(b"\x89PNG\r\n\x1a\nfake", (10, 58, 1024, 768))), \
             mock.patch.object(window, "geometry",
                               return_value=("1", (10, 58, 1024, 768))), \
             mock.patch.object(ui, "ocr_word_boxes", side_effect=fake_ocr) as ocr:
            box = window.find_keyed_label("af65354af1", offset=(0, 20), size=(380, 300))
        self.assertEqual(box, (150, 45, 176, 49))
        # The bounded region is respected: pane width 380, first chunk only.
        self.assertEqual(ocr.call_args_list[0][0][1], [10, 58 + 20, 380, 300])

    def test_keyed_label_uses_threshold_pass_for_low_contrast_theme_text(self):
        window = ui.OwnerWindow(":321", 4242, timeout=1)
        low_contrast = tsv([("af65354afl", 450, 75, 16.0)])
        inverted = tsv([("af65354af1", 450, 75, 78.0)])

        def fake_ocr(png, crop, scales, psm, threshold=None):
            if psm != "11":
                return [{"scale": 3.0, "tsv": ""}]
            return [{"scale": 3.0, "tsv": inverted if threshold == ui.FILLED_TEXT_THRESHOLD
                     else low_contrast}]

        with mock.patch.object(window, "capture",
                               return_value=(b"\x89PNG\r\n\x1a\nfake", (10, 58, 1024, 768))), \
             mock.patch.object(window, "geometry",
                               return_value=("1", (10, 58, 1024, 768))), \
             mock.patch.object(ui, "ocr_word_boxes", side_effect=fake_ocr) as ocr:
            box = window.find_keyed_label("af65354af1", offset=(0, 20), size=(380, 300))
        self.assertEqual(box, (150, 45, 176, 49))
        self.assertIn(ui.FILLED_TEXT_THRESHOLD,
                      [entry.args[4] for entry in ocr.call_args_list if len(entry.args) > 4])

    def test_keyed_label_threshold_pass_still_fails_closed_when_ambiguous(self):
        window = ui.OwnerWindow(":321", 4242, timeout=1)
        ambiguous = tsv([("af65354afl", 450, 75, 69.0), ("af65354af1", 450, 375, 71.0)])

        def fake_ocr(png, crop, scales, psm, threshold=None):
            if threshold is None:
                return [{"scale": 3.0, "tsv": ""}]
            return [{"scale": 3.0, "tsv": ambiguous if psm == "11" else ""}]

        with mock.patch.object(window, "capture",
                               return_value=(b"\x89PNG\r\n\x1a\nfake", (10, 58, 1024, 768))), \
             mock.patch.object(window, "geometry",
                               return_value=("1", (10, 58, 1024, 768))), \
             mock.patch.object(ui, "ocr_word_boxes", side_effect=fake_ocr):
            with self.assertRaises(ui.OwnerUiError):
                window.find_keyed_label("af65354af1", offset=(0, 20), size=(380, 300))

    def test_keyed_label_fails_closed_when_absent_ambiguous_or_low_confidence(self):
        window = ui.OwnerWindow(":321", 4242, timeout=1)
        present = tsv([("af65354afl", 450, 75, 69.0)])
        cases = [
            tsv([("Group", 30, 30, 96.0)]),                 # absent
            tsv([("af65354afl", 450, 75, 69.0),             # two rows
                 ("af65354af1", 450, 375, 71.0)]),
            tsv([("af65354afl", 450, 75, 20.0)]),           # below floor
        ]
        for text in cases:
            with mock.patch.object(window, "capture",
                                   return_value=(b"\x89PNG\r\n\x1a\nfake", (10, 58, 1024, 768))), \
                 mock.patch.object(window, "geometry",
                                   return_value=("1", (10, 58, 1024, 768))), \
                 mock.patch.object(ui, "ocr_word_boxes",
                                   side_effect=lambda *a, **k: [{"scale": 3.0, "tsv": text}]):
                with self.assertRaises(ui.OwnerUiError):
                    window.find_keyed_label("af65354af1", offset=(0, 20), size=(380, 300))

    def test_keyed_label_rejects_a_non_hex_or_overshort_anchor(self):
        window = ui.OwnerWindow(":321", 4242, timeout=1)
        with self.assertRaises(ui.OwnerUiError):
            window.find_keyed_label("recipient-", offset=(0, 20), size=(380, 300))
        with self.assertRaises(ui.OwnerUiError):
            window.find_keyed_label("af65", offset=(0, 20), size=(380, 300))

    def test_keyed_label_matches_the_five_hex_picker_suffix(self):
        window = ui.OwnerWindow(":321", 4242, timeout=1)
        rows = tsv([("90856", 801, 87, 96.0)])  # 3.0x coordinates below the dialog title

        def fake_ocr(png, crop, scales, psm, threshold=None):
            return [{"scale": 3.0, "tsv": rows if crop[0] == 10 and psm == "11" else ""}]

        with mock.patch.object(window, "capture",
                               return_value=(b"\x89PNG\r\n\x1a\nfake", (10, 58, 1024, 768))), \
             mock.patch.object(window, "geometry",
                               return_value=("1", (10, 58, 1024, 768))), \
             mock.patch.object(ui, "ocr_word_boxes", side_effect=fake_ocr):
            box = window.find_keyed_label("90856", offset=(0, 140), size=(1024, 628))
        self.assertEqual(box, (267, 169, 280, 173))

    @staticmethod
    def _toggle_frame(filled=None):
        from PIL import Image

        image = Image.new("RGB", (400, 200), (255, 255, 255))
        for x in range(300, 315):
            for y in range(90, 105):
                edge = x in (300, 314) or y in (90, 104)
                color = (100, 100, 100) if edge else (filled or (250, 250, 250))
                image.putpixel((x, y), color)
        buffer = io.BytesIO()
        image.save(buffer, format="PNG")
        return buffer.getvalue()

    def test_row_toggle_verifies_the_detected_control_pixels_changed(self):
        window = ui.OwnerWindow(":321", 4242, timeout=1)
        before = self._toggle_frame()
        after = self._toggle_frame(filled=(24, 127, 80))
        with mock.patch.object(window, "capture",
                               side_effect=[(before, (0, 0, 400, 200)),
                                            (after, (0, 0, 400, 200))]), \
             mock.patch.object(window, "click") as click:
            point = window.click_row_toggle((100, 90, 200, 102), reach=400)
        self.assertEqual(point, (307, 96))
        click.assert_called_once_with(307, 96)

    def test_row_toggle_fails_closed_when_the_control_does_not_change(self):
        window = ui.OwnerWindow(":321", 4242, timeout=1)
        frame = self._toggle_frame()
        with mock.patch.object(window, "capture",
                               side_effect=[(frame, (0, 0, 400, 200)),
                                            (frame, (0, 0, 400, 200))]), \
             mock.patch.object(window, "click"):
            with self.assertRaises(ui.OwnerUiError):
                window.click_row_toggle((100, 90, 200, 102), reach=400)

    def test_row_toggle_rejects_ambiguous_blocks(self):
        from PIL import Image

        image = Image.open(io.BytesIO(self._toggle_frame())).convert("RGB")
        for x in range(350, 365):
            for y in range(90, 105):
                image.putpixel((x, y), (120, 120, 120))
        buffer = io.BytesIO()
        image.save(buffer, format="PNG")
        window = ui.OwnerWindow(":321", 4242, timeout=1)
        with mock.patch.object(window, "capture",
                               return_value=(buffer.getvalue(), (0, 0, 400, 200))), \
             mock.patch.object(window, "click") as click:
            with self.assertRaises(ui.OwnerUiError):
                window.click_row_toggle((100, 90, 200, 102), reach=400)
        click.assert_not_called()

    def test_dialog_action_band_clicks_a_unique_footer_action(self):
        window = ui.OwnerWindow(":321", 4242, timeout=1)
        rows = tsv([("Send Invite", 552, 24, 96.0)])

        def fake_ocr(png, crop, scales, psm, threshold=None):
            return [{"scale": 2.0, "tsv": rows if crop[0] == 407 else ""}]

        with mock.patch.object(window, "capture",
                               return_value=(b"\x89PNG\r\n\x1a\nfake", (10, 58, 1024, 768))), \
             mock.patch.object(window, "geometry",
                               return_value=("1", (10, 58, 1024, 768))), \
             mock.patch.object(window, "find_box", return_value=(587, 631, 632, 642)), \
             mock.patch.object(ui, "ocr_word_boxes", side_effect=fake_ocr) as ocr, \
             mock.patch.object(window, "click") as click:
            point = window.click_dialog_action_band("Send Invite")
        self.assertEqual(point, (695, 622))
        click.assert_called_once_with(695, 622)
        self.assertEqual(ocr.call_args[0][1], [407, 665, 627, 59])

    def test_dialog_action_band_fails_closed_for_absent_or_low_confidence_action(self):
        window = ui.OwnerWindow(":321", 4242, timeout=1)
        for text in (tsv([("Cancel", 10, 10, 96.0)]),
                     tsv([("Send Invite", 552, 24, 40.0)])):
            with mock.patch.object(window, "capture",
                                   return_value=(b"\x89PNG\r\n\x1a\nfake", (10, 58, 1024, 768))), \
                 mock.patch.object(window, "geometry",
                                   return_value=("1", (10, 58, 1024, 768))), \
                 mock.patch.object(window, "find_box", return_value=(587, 631, 632, 642)), \
                 mock.patch.object(ui, "ocr_word_boxes",
                                   return_value=[{"scale": 2.0, "tsv": text}]), \
                 mock.patch.object(window, "click") as click:
                with self.assertRaises(ui.OwnerUiError):
                    window.click_dialog_action_band("Send Invite")
            click.assert_not_called()

    def test_ocr_dispatch_rejects_malformed_endpoint(self):
        with mock.patch.dict("os.environ", {"BORU_OCR_ENDPOINT": "not-an-endpoint"}):
            with self.assertRaises(ui.OwnerUiError):
                ui.ocr_word_boxes(b"png", [0, 0, 1, 1])


if __name__ == "__main__":
    unittest.main()
