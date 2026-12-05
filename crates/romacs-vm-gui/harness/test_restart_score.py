"""restart_score.py's pure parts: the store's sizes, the restart's split and
the successor's records."""
import json
from pathlib import Path
import statistics
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import restart_score  # noqa: E402


class StoreSizes(unittest.TestCase):
    def test_the_journals_have_the_median_the_tail_and_the_largest_asked(self):
        sizes = restart_score.journal_sizes(n=1494, median=.334, p90=2.9, largest=381)
        self.assertEqual(len(sizes), 1494)
        self.assertAlmostEqual(statistics.median(sizes), .334, places=2)
        self.assertAlmostEqual(sorted(sizes)[int(.9 * len(sizes))], 2.9, delta=.1)
        self.assertEqual(max(sizes), 381)


class Split(unittest.TestCase):
    RECORD = {'begun': 1000.0, 'verdict': 'verified', 'phases': [
        {'phase': 'old-gone', 'at': 4.4, 'detail': {}},
        {'phase': 'target-starting', 'at': 4.5, 'detail': {}},
        {'phase': 'target-serving', 'at': 5.0, 'detail': {}},
        {'phase': 'target-waiting', 'at': 6.0, 'detail': {'reason': 'no answer: no answer within 30s'}},
        {'phase': 'target-waiting', 'at': 34.0, 'detail': {'reason': 'init: not done'}},
        {'phase': 'target-up', 'at': 36.4, 'detail': {}},
        {'phase': 'verified', 'at': 36.5, 'detail': {'seconds': 36.5}}]}

    def test_the_parts_add_up_to_up_in(self):
        # The stall began 1.8 s after the start and ran 27.7 s.
        stall = {'t': 1000.0 + 4.5 + 1.8 + 27.7, 'ms': 27700}
        parts = restart_score.split(self.RECORD, stall, pressed=999.5)
        self.assertAlmostEqual(parts['asked to supervisor'], .5)
        self.assertAlmostEqual(parts['start to stall'], 1.8)
        self.assertAlmostEqual(parts['startup stall'], 27.7)
        self.assertAlmostEqual(parts['stall end to up'], 2.4)
        self.assertEqual(parts['up in'], 36.5)
        self.assertEqual(parts['waited for'], ['no answer: no answer within 30s', 'init: not done'])

    def test_a_startup_with_no_stall_has_no_stall_parts(self):
        parts = restart_score.split(self.RECORD, None, pressed=999.5)
        self.assertNotIn('startup stall', parts)
        self.assertEqual(parts['old exits'], 4.4)


class Records(unittest.TestCase):
    def test_the_verdict_is_read_off_the_record_alone(self):
        with tempfile.TemporaryDirectory() as where:
            restarts = Path(where)
            self.assertIsNone(restart_score.judged(restarts / 'none'))
            (restarts / 'r1.plan.json').write_text(json.dumps({'verdict': 'plan'}))
            (restarts / 'r1.inspect.json').write_text('{"v":1,"status":"ok","verdict":"reply"}\n')
            (restarts / 'r0.json').write_text('{"plan": {"id"')
            self.assertIsNone(restart_score.judged(restarts), 'no record has a verdict yet')
            (restarts / 'r1.json').write_text(json.dumps({'verdict': 'rolled-back', 'phases': []}))
            self.assertEqual(restart_score.judged(restarts)['verdict'], 'rolled-back')

    def test_the_successors_records_are_the_last_sessions(self):
        with tempfile.TemporaryDirectory() as where:
            log = Path(where) / 'usage.jsonl'
            log.write_text(''.join(json.dumps(r) + '\n' for r in (
                {'kind': 'session', 'event': 'start'}, {'kind': 'stall', 'during': 'startup', 'ms': 1},
                {'kind': 'session', 'event': 'start'}, {'kind': 'stall', 'during': 'startup', 'ms': 2})))
            records = restart_score.successor_records(log)
            self.assertEqual([r.get('ms') for r in records], [None, 2])
            log.write_text(json.dumps({'kind': 'session', 'event': 'start'}) + '\n')
            self.assertEqual(restart_score.successor_records(log), [], 'no successor wrote')

    def test_blocked_time_is_said_longest_first(self):
        stall = {'blocked_by': [['open', 'block', 900, 120.0], ['waitpid', 'block', 2, 15600.0]]}
        self.assertEqual(restart_score.by_api(stall), 'waitpid/block 15.60 s (2); open/block 0.12 s (900)')
        self.assertIsNone(restart_score.by_api(None))


class OldExit(unittest.TestCase):
    def test_the_exit_is_what_the_old_session_wrote_after_the_flush_before_the_restart(self):
        records = [
            {'kind': 'session', 'event': 'start'}, {'kind': 'main', 't': 900.0, 'instructions': 1},
            {'kind': 'scoreboard', 'act': 'restart'}, {'kind': 'main', 't': 999.0, 'instructions': 2},
            {'kind': 'stall', 'ms': 1500, 'samples': [['a']], 'ongoing': True},
            {'kind': 'main', 't': 1001.0, 'instructions': 3},
            {'kind': 'session', 'event': 'start'}, {'kind': 'main', 't': 1010.0, 'instructions': 4}]
        with tempfile.TemporaryDirectory() as where:
            log = Path(where) / 'usage.jsonl'
            log.write_text(''.join(json.dumps(r) + '\n' for r in records))
            exit = restart_score.exit_records(log, pressed=1000.0)
            self.assertEqual(exit['main']['instructions'], 3, 'the kill flush, not the one before the restart')
            self.assertEqual(exit['stall']['ms'], 1500)
            log.write_text(''.join(json.dumps(r) + '\n' for r in records[:2]))
            self.assertEqual(restart_score.exit_records(log, pressed=1000.0), {}, 'no note: no exit records')

    def test_a_stalls_samples_are_said_commonest_first_with_the_calls_in_progress(self):
        stall = {'samples': [['drain', 'at-exit', 'run-hooks', 'kill-emacs', 'restart'], ['gc'],
                             ['drain', 'at-exit', 'run-hooks', 'kill-emacs', 'other']],
                 'host_calls': [['fsync', 'block', 800], None]}
        self.assertEqual(restart_score.stacks(stall),
                         '2x drain < at-exit < run-hooks < kill-emacs; 1x gc | in calls [A]: fsync/block 800 ms')
        self.assertIsNone(restart_score.stacks(None))


if __name__ == '__main__':
    unittest.main()
