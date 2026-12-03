"""Synthetic frame evidence for the key-to-pixels endpoint."""
import unittest

from score import Frame, cursor, dominant, frame_slots, held_summary, ink, key_record, latency_summary, refresh_summary

PAPER = bytes((24, 24, 24, 255))
CARET = bytes((255, 0, 255, 255))
WHITE = bytes((224, 224, 224, 255))
GREEN = bytes((32, 200, 48, 255))
CELL = (4, 5, 2, 2)


def frames(*contents):
    return [Frame(i, i*8_333_333, i*8_333_333, CELL, b"".join(pixels))
            for i, pixels in enumerate(contents)]


class InkEndpoint(unittest.TestCase):
    def test_appearance_precedes_recolor(self):
        blank = [PAPER]*4
        first = [WHITE, WHITE, PAPER, WHITE]
        colored = [GREEN, GREEN, PAPER, GREEN]
        tape = frames([CARET]*4, blank, first, colored, colored, colored)
        row = key_record(tape, 1_000_000, CELL)
        self.assertEqual(row["tC_ns"], tape[1].ns)
        self.assertEqual(row["tL_ns"], tape[2].ns)
        self.assertIsNone(row["reason"])

    def test_cursor_only_and_unsettled_letters_are_refused(self):
        blank, letter = [PAPER]*4, [WHITE, PAPER, PAPER, PAPER]
        for tape in (frames([CARET]*4, blank, blank, blank),
                     frames([CARET]*4, blank, letter, blank)):
            with self.subTest(tape=tape):
                result = key_record(tape, 1, CELL)
                self.assertIsNone(result["tL_ns"])
                self.assertTrue(result["reason"])

    def test_space_is_recorded_without_a_letter_endpoint(self):
        blank = [PAPER]*4
        row = key_record(frames([CARET]*4, blank, blank, blank), 1, CELL, blank=True)
        self.assertIsNone(row["reason"])
        self.assertIsNone(row["tL_ns"])
        self.assertGreater(row["tC_ns"], row["t0_ns"])

    def test_a_caret_glow_is_not_ink(self):
        glow = bytes((105, 15, 105, 255))
        faint = bytes((0x35, 0x15, 0x35, 255))
        self.assertEqual(ink(glow + faint + WHITE + GREEN), bytes((0, 0, 1, 1)))

    def test_a_fringe_beside_a_glowing_caret_is_measured_from_its_lit_paper(self):
        # An open-sided glyph's fringe beside a soft bar caret (a "c" before
        # it): the glow tints it past the threshold from bare paper, so it
        # flickered as ink while the caret stood beside it.
        lit, fringe = bytes((0x36, 0x15, 0x36, 255)), bytes((0x36, 0x1e, 0x49, 255))
        cell = PAPER + lit + WHITE + fringe + PAPER + lit
        self.assertEqual(ink(cell)[3], 1)
        self.assertEqual(ink(cell, 2), bytes((0, 0, 1, 0, 0, 0)))

    def test_a_faint_fringe_beside_the_caret_keeps_its_unlit_verdict(self):
        # A quote's fringe just past the threshold (18494d, 49 from the
        # paper) under the caret's glow (364255): the glow is taken off by
        # its blend, not by subtraction, so it stays ink.
        lit, fringe = bytes((0x36, 0x15, 0x36, 255)), bytes((0x36, 0x42, 0x55, 255))
        self.assertEqual(ink(lit + fringe + lit + lit, 1), bytes((0, 1, 0, 0)))

    def test_a_caret_glow_on_a_glass_layer_is_not_ink(self):
        # A floating composer's glass is lighter than the fixture's paper,
        # and the caret's glow over it lies on the glass-to-caret line,
        # not the background's: ink, unless the glass is the paper.
        glass, glow = bytes((0x38, 0x38, 0x38, 255)), bytes((0x5c, 0x2f, 0x5c, 255))
        cell = CARET + glow + glass + glass
        self.assertEqual(dominant(cell), (0x38, 0x38, 0x38))
        self.assertEqual(ink(cell)[1], 1)
        self.assertEqual(ink(cell, paper=dominant(cell)), bytes(4))
        self.assertEqual(ink(cell[:4] + WHITE + cell[8:], paper=dominant(cell)), bytes((0, 1, 0, 0)))

    def test_caret_detection_stays_on_pixel_boundaries(self):
        green_then_caret = bytes((24, 255, 0, 255)) + CARET
        frame = Frame(0, 0, 0, (7, 3, 2, 1), green_then_caret)
        self.assertEqual(cursor(frame), (8, 3, 1, 1))


GLYPH_CELL = (10, 3, 6, 5)
COLOURS = {".": PAPER, "#": WHITE, "c": bytes((0, 255, 255, 255)), "M": CARET,
           "f": bytes((80, 80, 80, 255)), "g": bytes((24, 60, 60, 255))}
# A letter in a 6x5 cell: ink on its left and right halves, one faint fringe.
LETTER = ("##..##", "##..##", "######", "##..##", "##..#f")
CYAN = ("cc..cc", "cc..cc", "cccccc", "cc..cc", "cc..cg")
BLANK = ("......",) * 5
WRONG = (".##...", ".##...", ".##...", ".##...", ".##...")


def art(rows, caret_columns=()):
    return b"".join(CARET if x in caret_columns else COLOURS[ch]
                    for row in rows for x, ch in enumerate(row))


def glyphs(*contents):
    return [Frame(i, i*8_333_333, i*8_333_333, GLYPH_CELL, c if isinstance(c, bytes) else art(c))
            for i, c in enumerate(contents)]


CARET_CELL = ("MMMMMM",) * 5


class CursorCoveredInk(unittest.TestCase):
    def test_letter_beside_a_caret_over_half_the_cell(self):
        tape = glyphs(CARET_CELL, BLANK, art(LETTER, {3, 4, 5}), LETTER, LETTER)
        row = key_record(tape, 1, GLYPH_CELL)
        self.assertEqual(row["tL_ns"], tape[2].ns)
        self.assertEqual(row["tL_cursor_pixels"], 15)
        self.assertLess(row["tC_ns"], row["tL_ns"])

    def test_caret_hiding_most_of_the_ink_is_not_yet_the_letter(self):
        tape = glyphs(CARET_CELL, art(LETTER, {0, 1, 2, 3}), LETTER, LETTER)
        row = key_record(tape, 1, GLYPH_CELL)
        self.assertEqual(row["tL_ns"], tape[2].ns)
        self.assertEqual(row["tL_cursor_pixels"], 0)

    def test_caret_over_the_whole_cell_is_not_yet_the_letter(self):
        tape = glyphs(CARET_CELL, CARET_CELL, LETTER, LETTER)
        row = key_record(tape, 1, GLYPH_CELL)
        self.assertEqual(row["tL_ns"], tape[2].ns)
        self.assertEqual(row["tL_cursor_pixels"], 0)

    def test_without_a_caret_half_a_letter_is_not_the_letter(self):
        half = ("##....", "##....", "###...", "##....", "##....")
        tape = glyphs(CARET_CELL, half, LETTER, LETTER)
        self.assertEqual(key_record(tape, 1, GLYPH_CELL)["tL_ns"], tape[2].ns)

    def test_a_wrong_glyph_beside_the_caret_does_not_match(self):
        tape = glyphs(CARET_CELL, art(WRONG, {3, 4, 5}), WRONG, LETTER, LETTER)
        self.assertEqual(key_record(tape, 1, GLYPH_CELL)["tL_ns"], tape[3].ns)


class Recolouring(unittest.TestCase):
    def test_a_later_recolour_does_not_move_the_letter(self):
        tape = glyphs(CARET_CELL, BLANK, LETTER, LETTER, CYAN, CYAN, CYAN)
        row = key_record(tape, 1, GLYPH_CELL)
        self.assertEqual(row["tL_ns"], tape[2].ns)
        self.assertFalse(row["settled_before_next_key"])

    def test_the_settled_mask_comes_from_the_key_window(self):
        fringe_lost = ("##..##", "##..##", "######", "##..##", "##..#.")
        tape = glyphs(CARET_CELL, BLANK, LETTER, LETTER, fringe_lost, fringe_lost)
        row = key_record(tape, 1, GLYPH_CELL, settle_by=tape[4].ns)
        self.assertTrue(row["settled_before_next_key"])
        self.assertEqual(row["settled_ink_pixels"], 22)
        self.assertEqual(row["tL_ns"], tape[2].ns)

    def test_a_letter_still_drawing_at_the_next_key_settles_later(self):
        tape = glyphs(CARET_CELL, BLANK, BLANK, LETTER, LETTER)
        row = key_record(tape, 1, GLYPH_CELL, settle_by=tape[2].ns + 1)
        self.assertFalse(row["settled_before_next_key"])
        self.assertEqual(row["tL_ns"], tape[3].ns)


class PairedCloser(unittest.TestCase):
    """An electric pair's closer stands in the cell until the key moves it on."""

    def test_a_letter_replacing_a_closer_is_scored_by_its_own_ink(self):
        tape = glyphs(WRONG, WRONG, LETTER, LETTER)
        row = key_record(tape, 1, GLYPH_CELL)
        self.assertIsNone(row["reason"])
        self.assertTrue(row["over_ink"])
        self.assertEqual(row["tC_ns"], tape[2].ns)
        self.assertEqual(row["tL_ns"], tape[2].ns)

    def test_a_space_moving_a_closer_on_leaves_the_cell_blank(self):
        tape = glyphs(WRONG, WRONG, BLANK, BLANK)
        row = key_record(tape, 1, GLYPH_CELL, blank=True)
        self.assertIsNone(row["reason"])
        self.assertTrue(row["over_ink"])

    def test_a_closer_still_shown_at_the_next_key_is_not_the_settled_letter(self):
        tape = glyphs(WRONG, WRONG, WRONG, LETTER, LETTER)
        row = key_record(tape, 1, GLYPH_CELL, settle_by=tape[2].ns + 1)
        self.assertIsNone(row["reason"])
        self.assertFalse(row["settled_before_next_key"])
        self.assertEqual(row["tL_ns"], tape[3].ns)

    def test_a_previous_keys_late_closer_is_not_this_keys_letter(self):
        tape = glyphs(BLANK, WRONG, WRONG, WRONG, LETTER, LETTER)
        row = key_record(tape, 1, GLYPH_CELL, settle_by=tape[3].ns + 1)
        self.assertIsNone(row["reason"])
        self.assertFalse(row["settled_before_next_key"])
        self.assertEqual(row["tL_ns"], tape[4].ns)

    def test_unchanged_ink_is_no_evidence_of_the_key(self):
        tape = glyphs(LETTER, LETTER, LETTER, LETTER)
        self.assertEqual(key_record(tape, 1, GLYPH_CELL)["reason"],
                         "insertion cell shows the same ink before and after")

    def test_a_blank_cell_is_not_over_ink(self):
        tape = glyphs(BLANK, BLANK, LETTER, LETTER)
        self.assertFalse(key_record(tape, 1, GLYPH_CELL)["over_ink"])


class FrameAccounting(unittest.TestCase):
    def test_first_possible_and_second_present_at_both_refresh_rates(self):
        for hz in (120, 240):
            period = round(1e9/hz)
            stamps = [period*i for i in range(4)]
            t0 = period - 500_000
            with self.subTest(hz=hz):
                early = frame_slots(stamps, t0, period)
                second = frame_slots(stamps, t0, period*3)
                self.assertEqual(early, dict(first_possible_ns=period*2, second_possible_ns=period*3, frames_late=0))
                self.assertEqual(second["frames_late"], 1)
                self.assertTrue(refresh_summary([period*i for i in range(25)], hz)["verified"])
                self.assertFalse(refresh_summary([period*i for i in range(25)], 360-hz)["verified"])

    def test_p99_requires_one_hundred_ink_samples(self):
        row = dict(frames_late=0, t0_ns=1_000_000, tL_ns=2_000_000)
        blank = dict(t0_ns=1_000_000, tL_ns=None)
        self.assertIsNone(latency_summary([row]*99+[blank])["p99_ms"])
        self.assertEqual(latency_summary([row]*100)["p99_ms"], 1.0)

    def test_held_intervals_keep_coalesced_letters_and_exclude_press_delay(self):
        summary = held_summary([12_000_000, 34_000_000, 34_000_000, 56_000_000])
        self.assertEqual(summary["n"], 3)
        self.assertEqual(summary["p50_ms"], 22)
        self.assertEqual(summary["p95_ms"], 22)
        self.assertEqual(summary["max_ms"], 22)
        self.assertAlmostEqual(summary["cv"], 2**-.5)
        self.assertIsNone(held_summary([12_000_000])["cv"])


if __name__ == "__main__":
    unittest.main()
