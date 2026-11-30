"""Synthetic frame evidence for the key-to-pixels endpoint."""
import unittest

from score import Frame, frame_slots, held_summary, key_record, latency_summary, refresh_summary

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

    def test_cursor_hiding_most_ink_does_not_supply_it(self):
        shape = [WHITE, PAPER, WHITE, WHITE]
        tape = frames([CARET]*4, [WHITE, PAPER, CARET, CARET], shape, shape, shape)
        row = key_record(tape, 1, CELL)
        self.assertEqual(row["tL_ns"], tape[2].ns)
        self.assertEqual(row["tL_cursor_pixels"], 0)


WIDE = (4, 5, 4, 2)
# The settled letter: ink in the left half and the right half of each row.
LETTER = [WHITE, PAPER, WHITE, PAPER,
          WHITE, WHITE, PAPER, WHITE]


def wide(*contents):
    return [Frame(i, i*8_333_333, i*8_333_333, WIDE, b"".join(pixels))
            for i, pixels in enumerate(contents)]


def caret_over(columns, letter=LETTER):
    return [CARET if i % 4 in columns else pixel for i, pixel in enumerate(letter)]


class CursorCoveredInk(unittest.TestCase):
    def test_letter_beside_a_caret_over_half_the_cell(self):
        tape = wide([CARET]*8, [PAPER]*8, caret_over({2, 3}), LETTER, LETTER)
        row = key_record(tape, 1, WIDE)
        self.assertEqual(row["tL_ns"], tape[2].ns)
        self.assertEqual(row["tL_cursor_pixels"], 4)
        self.assertLess(row["tC_ns"], row["tL_ns"])

    def test_caret_over_the_whole_cell_is_not_yet_the_letter(self):
        tape = wide([CARET]*8, [CARET]*8, LETTER, LETTER)
        row = key_record(tape, 1, WIDE)
        self.assertEqual(row["tL_ns"], tape[2].ns)
        self.assertEqual(row["tL_cursor_pixels"], 0)

    def test_without_a_caret_the_masks_must_be_equal(self):
        half = [PAPER if i % 4 in {2, 3} else pixel for i, pixel in enumerate(LETTER)]
        tape = wide([CARET]*8, half, LETTER, LETTER)
        self.assertEqual(key_record(tape, 1, WIDE)["tL_ns"], tape[2].ns)

    def test_a_wrong_glyph_beside_the_caret_does_not_match(self):
        wrong = [PAPER, WHITE, PAPER, PAPER, WHITE, PAPER, PAPER, PAPER]
        tape = wide([CARET]*8, caret_over({2, 3}, wrong), LETTER, LETTER)
        self.assertEqual(key_record(tape, 1, WIDE)["tL_ns"], tape[2].ns)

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
