"""Evidence boundaries for the optional evaluator profile."""
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from lisp_share import Sample, classifier_line, key_windows, record_command, script_rows, sentence_samples
from run import args_for, share_report


class LispShare(unittest.TestCase):
    def test_perf_uses_only_the_evaluator_tid_and_instruction_period(self):
        command = record_command("perf", 123, "perf.data", "5,8")
        self.assertIn("--no-inherit", command)
        self.assertIn("--period", command)
        self.assertEqual(command[command.index("-t")+1], "123")
        self.assertNotIn("-p", command)
        self.assertEqual(command[command.index("-e")+1], "instructions:u")
        self.assertEqual(command[command.index("--clockid")+1], "mono")

    def test_perf_script_preserves_the_original_call_chain(self):
        lines = [
            "romacs-evaluato 123 42.123456789: 40000 instructions:u: \n",
            "          abcd malloc (/lib/libc.so)\n",
            "          def0 romacs_vm::threaded::form (/path/romacs)\n",
            "",
            "romacs-evaluato 123 43.000000001: 25003 instructions:u: \n",
        ]
        self.assertEqual(list(script_rows(lines)), [
            Sample(123, 42_123_456_789, 40000, "".join(lines[:3])),
            Sample(123, 43_000_000_001, 25003, lines[-1]),
        ])
        with self.assertRaisesRegex(ValueError, "lost"):
            list(script_rows(["PERF_RECORD_LOST lost 5"]))

    def test_window_filter_counts_an_overlap_once(self):
        samples = [Sample(123, stamp, 30, str(stamp)) for stamp in (10, 15, 20, 30)]
        self.assertEqual(sentence_samples(samples, [(9, 17), (11, 25)]), samples[:3])

    def test_an_unsettled_or_ambiguous_key_cannot_define_a_window(self):
        with self.assertRaisesRegex(ValueError, "unique ingress-to-drawn"):
            key_windows([{"receipts": []}])
        key = {"receipts": [{"monotonic_ingress_ns": 10, "key_to_drawn_ns": 50}]}
        self.assertEqual(key_windows([key]), [(10, 60)])

    def test_external_classifier_runs_in_isolated_python_and_retains_its_line(self):
        output = "file\tkey_work_period=25003\tlisp_leaf=25.0%\tlisp_on_stack=75.0%"
        result = subprocess.CompletedProcess([], 0, stdout=output+"\n", stderr="")
        with TemporaryDirectory() as directory, patch("lisp_share.subprocess.run", return_value=result) as run:
            root = Path(directory)
            classifier, script = root / "classifier.py", root / "sentence-perf-script.txt"
            self.assertEqual(classifier_line(classifier, script, root, {}), output)
            self.assertEqual(run.call_args.args[0], [sys.executable, "-I", str(classifier), str(script)])
            self.assertEqual((root / "classifier.stdout").read_text(), output+"\n")
        row = dict(fixture="text", status="classified", samples=1, sampled_period=25003,
                   classifier_line=output)
        report = share_report(dict(binary={"sha256": "abc"}, sessions=[row]))
        self.assertTrue(any(output in line for line in report))

    def test_external_classifier_refuses_multiple_output_lines(self):
        result = subprocess.CompletedProcess([], 0, stdout="first\nsecond\n", stderr="")
        with TemporaryDirectory() as directory, patch("lisp_share.subprocess.run", return_value=result):
            root = Path(directory)
            with self.assertRaisesRegex(ValueError, "one nonempty line"):
                classifier_line(root / "classifier.py", root / "sentence-perf-script.txt", root, {})

    def test_classifier_flag_requires_a_frame_pointer_binary(self):
        with patch("sys.stderr"), self.assertRaises(SystemExit) as failure:
            args_for(["smoke", "--native", ".", "--lisp-share-classifier", "classifier.py"])
        self.assertEqual(failure.exception.code, 2)


if __name__ == "__main__":
    unittest.main()
