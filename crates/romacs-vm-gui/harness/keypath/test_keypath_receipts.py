"""Evidence joins and the private app identity query."""
from pathlib import Path
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import apps
from receipts import draw_receipt, ingress_windows, map_settlements, terminal_draws, terminal_receipts


class Receipts(unittest.TestCase):
    def test_sparse_settlements_match_the_shared_origin(self):
        ingress = [1_000_000, 9_000_000, 22_000_000]
        events = [dict(ingress_ns=500_000, presentation=2), dict(ingress_ns=21_500_000)]
        joined, problem = map_settlements(ingress, events)
        self.assertIsNone(problem)
        self.assertEqual(joined, {ingress[0]: events[0], ingress[2]: events[1]})
        drawn = draw_receipt(ingress[0], joined[ingress[0]], [(3, 2_000_000)])
        self.assertEqual(drawn["drawn_presentation"], 3)
        self.assertEqual(drawn["key_to_drawn_ns"], 1_500_000)

    def test_ambiguous_origin_refuses_attribution(self):
        ingress = [1_000_000, 2_000_000, 3_000_000]
        events = [dict(ingress_ns=400_000), dict(ingress_ns=1_400_000)]
        joined, problem = map_settlements(ingress, events)
        self.assertEqual(joined, {})
        self.assertIn("uniquely", problem)

    def test_terminal_uses_the_draw_with_the_same_wayland_present(self):
        identity = dict(frame=1, presentation=4, draw_seq=7, clock_id=1)
        rows = [identity | dict(stage="present_call_end", ns=17),
                identity | dict(stage="presented", ns=20)]
        with patch("receipts.diagnostics", return_value=rows):
            draws = terminal_draws(Path("present"))
        key = dict(tL_ns=20)
        self.assertEqual(terminal_receipts([15], key, draws)[0]["key_to_drawn_ns"], 2)
        self.assertIsNone(terminal_receipts([11], dict(tL_ns=21), draws)[0]["key_to_drawn_ns"])
        self.assertEqual([r["key_to_drawn_ns"] for r in terminal_receipts([13, 15], key, draws)], [None, None])

    def test_romacs_identity_query_uses_a_private_matching_runtime(self):
        script = Path(__file__)
        args = SimpleNamespace(runtime=script.parent, lisp=None, grammars=None)
        result = SimpleNamespace(stdout="32.0.50", stderr="", returncode=0)
        original = {"HOME": "private"}
        with patch.object(apps.subprocess, "run", return_value=result) as run:
            identity = apps.version(script, "romacs", original, args)
        self.assertEqual(identity["version"], "32.0.50")
        self.assertEqual(run.call_args.kwargs["env"]["ROMACS_RUNTIME_ROOT"], str(script.parent))
        self.assertEqual(original, {"HOME": "private"})


class SentenceIngress(unittest.TestCase):
    def test_delayed_ingress_is_joined_by_order_within_one_train(self):
        keys = [dict(t0_ns=0, end_ns=10), dict(t0_ns=10, end_ns=20),
                dict(t0_ns=40, end_ns=50)]
        matches = list(ingress_windows("sentence", keys, [13, 16, 25, 44]))
        self.assertEqual(matches, list(zip(keys, [[13], [16], [44]], [None]*3)))

    def test_missing_receipt_refuses_the_train_instead_of_shifting_keys(self):
        keys = [dict(t0_ns=0, end_ns=10), dict(t0_ns=10, end_ns=20)]
        matches = list(ingress_windows("sentence", keys, [13]))
        self.assertEqual([stamps for _, stamps, _ in matches], [[], [13]])
        self.assertTrue(all(problem for _, _, problem in matches))


if __name__ == "__main__":
    unittest.main()
