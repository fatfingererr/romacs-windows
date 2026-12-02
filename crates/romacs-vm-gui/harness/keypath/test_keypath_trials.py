"""Sentence positions, held sequences and per-key refusal accounting."""
import unittest

from run import refusals
from score import Frame, held_summary
from trials import Marker, continuity, held_letters, score_tap

PAPER = bytes((24, 24, 24, 255))
CARET = bytes((255, 0, 255, 255))
INK = bytes((224, 224, 224, 255))
MARKER = Marker((4, 0, 1, 1), 4, (0, 0, 24, 1))


def frame(seq, caret, letters=()):
    pixels = [PAPER]*24
    for x in letters:
        pixels[x] = INK
    pixels[caret] = CARET
    return Frame(seq, seq*10_000_000, seq*10_000_000, MARKER.roi, b"".join(pixels))


class Sentence(unittest.TestCase):
    def test_delayed_caret_does_not_override_the_known_column(self):
        tape = [frame(0, 4), frame(1, 4), frame(2, 4), frame(3, 4),
                frame(4, 12, [5, 9]), frame(5, 12, [5, 9])]
        first = score_tap(tape, dict(sent_ns=11_000_000, char="i"), 25_000_000, MARKER, 0)
        second = score_tap(tape, dict(sent_ns=25_000_000, char="f"), 60_000_000, MARKER, 1, first)
        self.assertIsNone(second["reason"])
        self.assertEqual(second["cell"], (8, 0, 4, 1))
        self.assertEqual(second["tL_ns"], 40_000_000)
        self.assertEqual(second["old_caret"], (4, 0, 1, 1))

    def test_stable_shifted_caret_selects_the_observed_blank_cell(self):
        tape = [frame(0, 8), frame(1, 8), frame(2, 12, [9]), frame(3, 12, [9])]
        key = score_tap(tape, dict(sent_ns=11_000_000, char="i"), 40_000_000, MARKER, 0)
        self.assertIsNone(key["reason"])
        self.assertEqual(key["expected_cell"], (4, 0, 4, 1))
        self.assertEqual(key["cell_shift_px"], (4, 0))
        self.assertEqual(key["tL_ns"], 20_000_000)


class RefusalAccounting(unittest.TestCase):
    def test_exactly_one_in_twenty_is_excluded_without_refusing_its_row(self):
        keys = [dict(reason=None) for _ in range(19)] + [dict(reason="missing ink")]
        row = dict(phases=dict(single=keys), errors={})
        self.assertEqual(refusals(row, "single"), dict(status="joined", attempted=20, refused=1,
                                                        reason=None, reasons={"missing ink": 1}))
        keys.pop(0)
        self.assertEqual(refusals(row, "single")["status"], "refused")

    def test_held_counts_each_letter_and_does_not_bridge_refused_intervals(self):
        tape = [frame(0, 4), frame(1, 12, [5, 9]), frame(2, 16, [5, 9, 13]),
                frame(3, 16, [5, 9, 13])]
        letters, problem = held_letters(tape, 1, MARKER)
        continuity(tape, letters, 1)
        self.assertIsNone(problem)
        self.assertEqual([letter["tL_ns"] for letter in letters], [10_000_000]*2+[20_000_000])
        self.assertTrue(all(letter["reason"] is None for letter in letters))

    def test_a_dropped_commit_refuses_the_repeat_after_it(self):
        # A commit is missing between the first letter's present and the
        # second's: the second may have shown earlier, unseen.
        tape = [frame(0, 4), frame(1, 8, [5]), frame(3, 12, [5, 9]), frame(4, 12, [5, 9])]
        letters, _ = held_letters(tape, 1, MARKER)
        continuity(tape, letters, 1)
        self.assertIsNone(letters[0]["reason"])
        self.assertEqual(letters[1]["reason"], "discontinuous commit sequence or present clock")
        self.assertEqual(held_summary([10_000_000, None, 20_000_000, 40_000_000])["p50_ms"], 20)
