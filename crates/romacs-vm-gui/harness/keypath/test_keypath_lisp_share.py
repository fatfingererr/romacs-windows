"""Pure evidence boundaries for the optional evaluator profile."""
import unittest

from lisp_share import Sample, key_windows, record_command, script_rows, summarize
from run import share_report


class LispShare(unittest.TestCase):
    def test_perf_uses_only_the_evaluator_tid_and_instruction_period(self):
        command = record_command("perf", 123, "perf.data", "5,8")
        self.assertIn("--no-inherit", command)
        self.assertIn("--period", command)
        self.assertEqual(command[command.index("-t")+1], "123")
        self.assertNotIn("-p", command)
        self.assertEqual(command[command.index("-e")+1], "instructions:u")
        self.assertEqual(command[command.index("--clockid")+1], "mono")

    def test_perf_script_preserves_weight_time_and_leaf_first_order(self):
        lines = [
            "romacs-evaluato 123 42.123456789: 40000 instructions:u: \n",
            "          abcd malloc (/lib/libc.so)\n",
            "          def0 romacs_vm::threaded::form (/path/romacs)\n",
            "romacs-evaluato 123 43.000000001: 25003 instructions:u: \n",
        ]
        self.assertEqual(list(script_rows(lines)), [
            Sample(123, 42_123_456_789, 40000, ("malloc", "romacs_vm::threaded::form")),
            Sample(123, 43_000_000_001, 25003, ()),
        ])
        with self.assertRaisesRegex(ValueError, "lost"):
            list(script_rows(["PERF_RECORD_LOST lost 5"]))

    def test_summary_uses_weight_nearest_owner_and_counts_overlaps_once(self):
        samples = [Sample(123, 10, 30, ("external", "native", "lisp")),
                   Sample(123, 15, 60, ("lisp", "native")),
                   Sample(123, 20, 10, ("unknown",)),
                   Sample(123, 30, 50, ("lisp",))]
        classifier = {"lisp": "lisp", "native": "native"}.get
        row = summarize(samples, [(9, 17), (11, 25)], classifier)
        self.assertEqual(row["samples"], 3)
        self.assertEqual(row["outside_samples"], 1)
        self.assertEqual(row["sampled_period"], 100)
        self.assertEqual(row["shares"], {"lisp": .6, "native": .3, "unclassified": .1})

    def test_an_unsettled_or_ambiguous_key_cannot_define_a_window(self):
        with self.assertRaisesRegex(ValueError, "unique ingress-to-drawn"):
            key_windows([{"receipts": []}])
        key = {"receipts": [{"monotonic_ingress_ns": 10, "key_to_drawn_ns": 50}]}
        self.assertEqual(key_windows([key]), [(10, 60)])

    def test_pending_classifier_retains_raw_weight_without_percentages(self):
        row = summarize([Sample(123, 11, 50, ("known",))], [(10, 12)], None)
        self.assertEqual(row["status"], "pending")
        self.assertEqual(row["sampled_period"], 50)
        self.assertNotIn("shares", row)
        report = share_report({"binary": {"sha256": "abc"}, "sessions": [row | {"fixture": "text"}]})
        self.assertIn("## UNTIMED Lisp share", report)
        self.assertTrue(any("| text | pending | 1 | 50 |" in line for line in report))


if __name__ == "__main__":
    unittest.main()
