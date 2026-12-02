from contextlib import redirect_stderr, redirect_stdout
import importlib.machinery
import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).resolve().parents[1] / 'record-stage-bars'
LOADER = importlib.machinery.SourceFileLoader('record_stage_bars', str(SCRIPT))
SPEC = importlib.util.spec_from_loader(LOADER.name, LOADER)
recorder = importlib.util.module_from_spec(SPEC)
LOADER.exec_module(recorder)


class Measurement(unittest.TestCase):
    def test_harness_finds_randr_beside_the_pinned_compositor(self):
        with tempfile.TemporaryDirectory() as scratch:
            work = Path(scratch)
            headless = work / 'headless'
            headless.mkdir()
            randr = headless / 'wlr-randr'
            randr.touch(mode=0o700)
            env = {'ROMACS_TOOLCHAIN_BIN': str(work / 'rust'),
                   'ROMACS_TEST_LABWC': str(headless / 'labwc'),
                   'PATH': '/usr/bin:/bin', 'XDG_RUNTIME_DIR': '/run/user/live',
                   'CARGO_INCREMENTAL': '1'}

            def write_empty_draft(command, **_):
                if '--write-bars' in command:
                    Path(command[command.index('--write-bars') + 1]).write_text('{}')

            with patch.object(recorder.subprocess, 'run', side_effect=write_empty_draft) as run:
                recorder.measure('display', work / 'bars.json', work / 'target', work, env)
            child = run.call_args.kwargs['env']
            self.assertEqual(shutil.which('wlr-randr', path=child['PATH']), str(randr))
            self.assertEqual(child['PATH'].split(':')[0], env['ROMACS_TOOLCHAIN_BIN'])
            self.assertEqual(child['XDG_RUNTIME_DIR'], env['XDG_RUNTIME_DIR'])
            self.assertEqual(run.call_args_list[0].kwargs['env']['CARGO_INCREMENTAL'], '0')

    def test_three_runs_merge_the_loosest_figures(self):
        with tempfile.TemporaryDirectory() as scratch:
            work = Path(scratch)
            bars = work / 'bars.json'
            env = {'ROMACS_TOOLCHAIN_BIN': '/rust', 'ROMACS_TEST_LABWC': '/headless/labwc'}
            readings = iter([
                {'own_instructions': 100, 'bytes_uploaded': 20, 'rows_reused': 37,
                 'extra_frames': 'report', 'extra_own_instructions': None, 'note': 'why'},
                {'own_instructions': 120, 'bytes_uploaded': 10, 'rows_reused': 36,
                 'extra_frames': 0, 'extra_own_instructions': 5, 'note': 'new reason'},
                {'own_instructions': 110, 'bytes_uploaded': 30, 'rows_reused': 38,
                 'extra_frames': None, 'extra_own_instructions': None, 'note': None},
            ])
            outputs, drafts = [], []

            def run(command, **_):
                if '--write-bars' not in command:
                    return
                outputs.append(command[command.index('--output') + 1])
                draft = Path(command[command.index('--write-bars') + 1])
                drafts.append(draft)
                draft.write_text(json.dumps({'typed': next(readings)}))

            with patch.object(recorder.subprocess, 'run', side_effect=run) as spawn:
                draft = recorder.measure('render', bars, work / 'target', work, env)

            self.assertEqual(spawn.call_count, 4)
            self.assertEqual(spawn.call_args_list[0].args[0][:2], ['cargo', 'build'])
            self.assertEqual(len(set(outputs)), 3)
            self.assertEqual(len(set(drafts)), 3)
            self.assertEqual(draft, {'typed': {
                'own_instructions': 120, 'bytes_uploaded': 30, 'rows_reused': 36,
                'extra_frames': 'report', 'extra_own_instructions': 5, 'note': 'why',
            }})

    def record_with_failure(self, failure_call, exit_code):
        with tempfile.TemporaryDirectory() as scratch:
            work = Path(scratch)
            bars = work / 'display_stages_bars.json'
            before = '{"typed": {"step_instructions": 100}}\n'
            bars.write_text(before)
            env = {'ROMACS_TOOLCHAIN_BIN': '/rust', 'ROMACS_TEST_LABWC': '/headless/labwc',
                   'CARGO_TARGET_DIR': str(work / 'target')}
            writer = SimpleNamespace(bar_writer_allowed=lambda root: True)
            stdout, stderr = io.StringIO(), io.StringIO()

            def run(command, **_):
                if spawn.call_count == failure_call:
                    raise subprocess.CalledProcessError(exit_code, command)
                if '--write-bars' in command:
                    draft = Path(command[command.index('--write-bars') + 1])
                    draft.write_text('{"typed":{"step_instructions":80}}')

            with (patch.object(recorder, 'ROOT', work), patch.object(recorder, 'STAGES', work),
                  patch.dict(sys.modules, {'display_stages_live': writer}), patch.dict(os.environ, env),
                  patch.object(sys, 'argv', [str(SCRIPT), 'display']),
                  patch.object(sys, 'path', sys.path.copy()),
                  patch.object(sys, 'dont_write_bytecode', True),
                  patch.object(recorder.subprocess, 'run', side_effect=run) as spawn,
                  redirect_stdout(stdout), redirect_stderr(stderr)):
                status = recorder.main()

            self.assertEqual(bars.read_text(), before)
            self.assertEqual(spawn.call_count, failure_call)
            return status, stdout.getvalue(), stderr.getvalue()

    def test_a_failing_run_leaves_bars_unchanged(self):
        status, stdout, stderr = self.record_with_failure(failure_call=3, exit_code=1)
        self.assertEqual(status, 0)
        self.assertIn('display_stages_bars.json unchanged', stdout)
        self.assertIn('display harness run 2 exited 1', stderr)

    def test_other_failures_still_fail(self):
        for failure_call, exit_code in [(1, 1), (3, 2)]:
            with self.subTest(failure_call=failure_call, exit_code=exit_code):
                status, stdout, _ = self.record_with_failure(failure_call, exit_code)
                self.assertEqual(status, exit_code)
                self.assertEqual(stdout, '')


class Publication(unittest.TestCase):
    def test_changed_snapshot_keeps_existing_workload_and_metric_order(self):
        with tempfile.TemporaryDirectory() as scratch:
            current = Path(scratch) / 'bars.json'
            current.write_text('{"first":{"count_note":"why","count":5},"second":{"count":5}}')
            draft = {'second': {'count': 5}, 'third': {'count': 1}, 'first': {'count': 4, 'new': 1}}
            self.assertTrue(recorder.publish(current, draft, 'display'))
            updated = json.loads(current.read_text())
            self.assertEqual(list(updated), ['first', 'second', 'third'])
            self.assertEqual(list(updated['first']), ['count_note', 'count', 'new'])
            self.assertEqual(updated['first'], {'count_note': 'why', 'count': 4, 'new': 1})

    def test_tightens_cost_and_reuse_without_changing_coverage(self):
        with tempfile.TemporaryDirectory() as scratch:
            current = Path(scratch) / 'bars.json'
            current.write_text(json.dumps({
                'typed': {'rows_reused': 36, 'glyphs_walked': 228, 'own_instructions': 1_000,
                          'extra_frames': 'report', 'own_instructions_note': 'why'},
                'scroll': {'rows_reused': 42},
            }))
            draft = {'typed': {'rows_reused': 37, 'glyphs_walked': 200, 'own_instructions': 1_001,
                               'extra_frames': 0, 'bytes_uploaded': 80_000},
                     'scroll': {'rows_reused': 40}}
            self.assertTrue(recorder.publish(current, draft, 'render'))
            self.assertEqual(json.loads(current.read_text()), {
                'typed': {'rows_reused': 37, 'glyphs_walked': 200, 'own_instructions': 1_000,
                          'extra_frames': 'report', 'own_instructions_note': 'why', 'bytes_uploaded': 80_000},
                'scroll': {'rows_reused': 42},
            })

    def test_an_unchanged_snapshot_retains_its_bytes(self):
        with tempfile.TemporaryDirectory() as scratch:
            current = Path(scratch) / 'bars.json'
            before = '{"typed": {"windows_rebuilt": 2, "step_instructions": 100}}\n'
            current.write_text(before)
            draft = {'typed': {'step_instructions': 109, 'windows_rebuilt': 2}}
            self.assertFalse(recorder.publish(current, draft, 'display'))
            self.assertEqual(current.read_text(), before)
            self.assertCountEqual(Path(scratch).iterdir(), [current])

    def test_a_new_metric_and_tighter_limit_replace_just_the_snapshot(self):
        with tempfile.TemporaryDirectory() as scratch:
            current = Path(scratch) / 'bars.json'
            current.write_text('{"typed":{"windows_rebuilt":2,"step_instructions":100}}')
            draft = {'typed': {'step_instructions': 109, 'windows_rebuilt': 1, 'rows_wrapped': 0}}
            self.assertTrue(recorder.publish(current, draft, 'display'))
            self.assertEqual(json.loads(current.read_text()),
                             {'typed': {'windows_rebuilt': 1, 'step_instructions': 100, 'rows_wrapped': 0}})
            self.assertCountEqual(Path(scratch).iterdir(), [current])
