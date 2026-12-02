"""The cursor-motion endpoint: arrival at the destination, steps and keys."""
import unittest

from lab import CONTROL
from motion import B, DOWN, F, MOTIONS, RIGHT, arrival, held_steps, row_ink
from run import workloads
from score import Frame, carets_apart
from trials import PHASES, Row

PAPER = bytes((24, 24, 24, 255))
CARET = bytes((255, 0, 255, 255))
INK = bytes((224, 224, 224, 255))
WIDTH, HEIGHT, PITCH = 32, 12, 4
ROI = (0, 0, WIDTH, HEIGHT)


def frame(seq, carets=(), inked=(), pixels=True):
    """A present whose carets are (x, y) boxes 1 px wide and 3 tall."""
    grid = [PAPER] * (WIDTH*HEIGHT)
    for x, y in inked:
        grid[y*WIDTH + x] = INK
    for x, y in carets:
        for row in range(y, y+3):
            grid[row*WIDTH + x] = CARET
    return Frame(seq, seq*10_000_000, seq*10_000_000, ROI, b"".join(grid) if pixels else None)


ORIGIN = (4, 0, 1, 3)


class Arrival(unittest.TestCase):
    def test_the_first_present_with_the_caret_at_its_destination(self):
        tape = [frame(0, [(4, 0)]), frame(1, [(4, 0)]), frame(2, [(8, 0)]), frame(3, [(8, 0)]), frame(4, [(8, 0)])]
        key = arrival(tape, 11_000_000, ORIGIN, 0, PITCH)
        self.assertIsNone(key["reason"])
        self.assertEqual(key["destination"], (8, 0, 1, 3))
        self.assertEqual(key["tL_ns"], tape[2].ns)
        self.assertEqual(key["frames_late"], 0)

    def test_a_caret_away_from_its_origin_refuses_the_key(self):
        tape = [frame(0, [(8, 0)]), frame(2, [(12, 0)]), frame(3, [(12, 0)]), frame(4, [(12, 0)])]
        self.assertEqual(arrival(tape, 11_000_000, ORIGIN, 0, PITCH)["reason"],
                         "caret not at its origin before the key")

    def test_a_present_without_pixels_before_arrival_refuses_the_key(self):
        tape = [frame(0, [(4, 0)]), frame(2, pixels=False), frame(3, [(8, 0)]), frame(4, [(8, 0)])]
        self.assertEqual(arrival(tape, 11_000_000, ORIGIN, 0, PITCH)["reason"],
                         "missing pixels before the caret's arrival")

    def test_forward_motion_is_one_cell_on_the_same_row(self):
        two = [frame(0, [(4, 0)]), frame(2, [(12, 0)]), frame(3, [(12, 0)]), frame(4, [(12, 0)])]
        self.assertEqual(arrival(two, 11_000_000, ORIGIN, 0, PITCH)["reason"],
                         "caret did not move one cell forward on its row")
        both = [frame(0, [(4, 0)]), frame(2, [(4, 0), (8, 0)]), frame(3, [(4, 0), (8, 0)])]
        self.assertEqual(arrival(both, 11_000_000, ORIGIN, 0, PITCH)["reason"], "more than one caret drawn")

    def test_a_taller_caret_on_a_heading_row_is_still_one_caret(self):
        def tall(seq, x, y, height):
            grid = [PAPER] * (WIDTH*HEIGHT)
            for row in range(y, y+height):
                grid[row*WIDTH + x] = CARET
            return Frame(seq, seq*10_000_000, seq*10_000_000, ROI, b"".join(grid))
        tape = [tall(0, 4, 0, 3), tall(2, 4, 4, 5), tall(3, 4, 4, 5), tall(4, 4, 4, 5)]
        key = arrival(tape, 11_000_000, ORIGIN, 1, PITCH)
        self.assertIsNone(key["reason"])
        self.assertEqual(key["destination"], (4, 4, 1, 5))

    def test_a_glyph_stroke_across_a_block_caret_is_still_one_caret(self):
        grid = [CARET] * (WIDTH*HEIGHT)
        for x in range(WIDTH):
            grid[5*WIDTH + x] = PAPER  # one row of a glyph drawn over the whole block
        self.assertFalse(carets_apart(Frame(0, 0, 0, ROI, b"".join(grid))))

    def test_moving_down_may_change_column(self):
        tape = [frame(0, [(4, 0)]), frame(2, [(4, 0)]), frame(3, [(1, 4)]), frame(4, [(1, 4)]), frame(5, [(1, 4)])]
        key = arrival(tape, 11_000_000, ORIGIN, 1, PITCH)
        self.assertIsNone(key["reason"])
        self.assertEqual(key["tL_ns"], tape[2].ns)
        self.assertEqual(key["frames_late"], 1)

    def test_a_caret_that_stays_is_no_arrival(self):
        tape = [frame(0, [(4, 0)]), frame(2, [(4, 0)]), frame(3, [(4, 0)])]
        self.assertEqual(arrival(tape, 11_000_000, ORIGIN, 1, PITCH)["reason"],
                         "caret stayed at its origin until the settle deadline")

    def test_a_move_up_is_not_down(self):
        tape = [frame(0, [(4, 4)]), frame(2, [(4, 0)]), frame(3, [(4, 0)])]
        self.assertEqual(arrival(tape, 11_000_000, (4, 4, 1, 3), 1, PITCH)["reason"], "caret did not move one row down")

    def test_ink_beside_the_destination_is_a_continuation_row(self):
        landed = frame(3, [(4, 4)], inked=[(10, 5)])
        self.assertTrue(row_ink(landed, (4, 4, 1, 3), PITCH))
        self.assertFalse(row_ink(frame(3, [(4, 4)]), (4, 4, 1, 3), PITCH))


class HeldSteps(unittest.TestCase):
    def test_moves_shown_together_are_steps_at_one_present(self):
        tape = [frame(0, [(4, 0)]), frame(1, [(8, 0)]), frame(2, [(16, 0)]), frame(3, [(16, 0)])]
        steps, problem = held_steps(tape, 1, ORIGIN, 0, PITCH)
        self.assertIsNone(problem)
        self.assertEqual([step["tL_ns"] for step in steps], [tape[1].ns, tape[2].ns, tape[2].ns])

    def test_a_row_down_is_the_smallest_move_seen(self):
        tape = [frame(0, [(4, 0)]), frame(1, [(4, 3)]), frame(2, [(4, 9)])]
        steps, problem = held_steps(tape, 1, ORIGIN, 1, PITCH)
        self.assertIsNone(problem)
        self.assertEqual(len(steps), 3)

    def test_repeats_shown_at_one_present_count_by_the_caret_height(self):
        tape = [frame(0, [(4, 0)]), frame(1, [(4, 9)])]
        steps, problem = held_steps(tape, 1, ORIGIN, 1, PITCH)
        self.assertIsNone(problem)
        self.assertEqual(len(steps), 3)

    def test_a_part_row_move_down_is_a_scrolled_view(self):
        tall = (4, 0, 1, 8)  # a row is the caret's height; this move is a quarter of it
        tape = [frame(0, [(4, 0)]), frame(1, [(4, 2)])]
        self.assertEqual(held_steps(tape, 1, tall, 1, PITCH)[1], "caret moved by part of a row: the view scrolled")

    def test_every_step_of_a_move_after_a_present_without_pixels_is_refused(self):
        tape = [frame(0, [(4, 0)]), frame(1, pixels=False), frame(2, [(12, 0)])]
        steps, _ = held_steps(tape, 1, ORIGIN, 0, PITCH)
        self.assertEqual([step["reason"] for step in steps], ["missing pixels before this step"] * 2)

    def test_a_held_key_starts_from_the_caret_at_its_origin(self):
        moved = [frame(0, [(8, 0)]), frame(1, [(12, 0)])]
        self.assertEqual(held_steps(moved, 1, ORIGIN, 0, PITCH), ([], "caret not at its origin before the key"))
        blind = [frame(0, pixels=False), frame(1, [(8, 0)])]
        self.assertEqual(held_steps(blind, 1, ORIGIN, 0, PITCH), ([], "missing pixels before the key"))


class Keys(unittest.TestCase):
    def test_emacsen_press_their_commands_and_the_others_arrows(self):
        self.assertEqual(MOTIONS["forward"].keys("romacs"), ((F, CONTROL), (B, CONTROL)))
        self.assertEqual(MOTIONS["forward"].keys("ghostty")[0], (RIGHT, 0))

    def test_workloads_per_fixture(self):
        row = lambda fixture: Row("romacs", fixture, 120, True)
        self.assertEqual(workloads(row("wrap")), DOWN)
        self.assertEqual(workloads(row("chat")), PHASES)
        self.assertEqual(workloads(row("text"))[:3], PHASES)
        self.assertIn("down-held", workloads(row("terminal")))

    def test_a_selection_keeps_only_its_rows(self):
        row = lambda fixture: Row("romacs", fixture, 120, True)
        self.assertEqual(workloads(row("text"), "letters"), PHASES)
        self.assertEqual(workloads(row("wrap"), "letters"), ())
        self.assertEqual(workloads(row("chat"), "motion"), ())
        self.assertEqual(workloads(row("terminal"), "motion")[0], "forward")


if __name__ == "__main__":
    unittest.main()
