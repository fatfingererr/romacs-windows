import contextlib
import io
import json
from pathlib import Path
import runpy
import subprocess
import unittest
from unittest.mock import patch


HOOK = Path(__file__).resolve().parents[1] / "forge-notify"
PAYLOAD = {
    "session": 'id"\\name', "request": "r1", "branch": 'feat/"x"',
    "merge": "abc", "revert_request": "r2", "report": "/tmp/a\\b",
    "tests": [{"kind": "rust", "binary_id": "vm", "test": "test_it"}],
}


class ForgeNotifyTests(unittest.TestCase):
    def test_sends_formatted_message_as_lisp_strings(self):
        main = runpy.run_path(str(HOOK))["main"]
        with (
            patch("sys.argv", [str(HOOK), "--server", "editor"]),
            patch("sys.stdin", io.StringIO(json.dumps(PAYLOAD))),
            patch("subprocess.run", return_value=subprocess.CompletedProcess([], 0)) as run,
        ):
            self.assertEqual(main(), 0)
        self.assertEqual(run.call_args.args[0], [
            "romacs", "--server", "editor", "--no-start", "--eval",
            r'(romacs-agent-forge-notify "id\"\\name" "Forge reverted your landing '
            r'abc (r1, feat/\"x\"): vm$test_it failed in the post-landing suite. '
            r'Revert request r2 is queued first. Report: /tmp/a\\b. '
            r'Fix forward on your branch and resubmit.")',
        ])

    def test_client_failure_is_one_error_line(self):
        main = runpy.run_path(str(HOOK))["main"]
        for outcome in (
            {"return_value": subprocess.CompletedProcess([], 1, stderr="Connection refused\n")},
            {"side_effect": FileNotFoundError("Client executable unavailable")},
        ):
            with self.subTest(outcome=outcome):
                stderr = io.StringIO()
                with (
                    patch("sys.argv", [str(HOOK), "--server", "missing"]),
                    patch("sys.stdin", io.StringIO(json.dumps(PAYLOAD))),
                    patch("subprocess.run", **outcome) as run,
                    contextlib.redirect_stderr(stderr),
                ):
                    self.assertEqual(main(), 1)
                run.assert_called_once()
                self.assertEqual(len(stderr.getvalue().splitlines()), 1)
