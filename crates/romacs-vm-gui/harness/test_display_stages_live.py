"""display_stages_live.py's pure parts: steps, figures, refusals, bars and the table."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import display_stages_live as d

NAMES = ('step-instructions', 'collections', 'cycles', 'instructions', 'conses', 'windows-rebuilt', 'band-expansions', 'layouts',
         'frames-submitted', 'lines-laid', 'rows-wrapped', 'trigger-instructions')
IDLE = {'name': 'idle', 'paints': False}
PAINTS = {'name': 'typed', 'paints': True}


def readings(*rows):
    """Readings whose consecutive differences are ROWS, each NAMES' counts."""
    out, total = [dict.fromkeys(NAMES, 0)], dict.fromkeys(NAMES, 0)
    for row in rows:
        row = (*row, *[0] * (len(NAMES) - len(row)))
        total = {name: total[name] + count for name, count in zip(NAMES, row)}
        out.append(total)
    return out


# A step of 900 instructions, 500 of them in one redisplay that built one
# window, expanded two bands, submitted a frame and laid one line out, one
# row of it wrapped.
STEP = (900, 0, 1, 500, 7, 1, 2, 0, 1, 1, 1)
QUIET = (300, 0, 1, 100, 0, 0, 2, 0, 0)


class Figures(unittest.TestCase):
    def test_a_step_is_the_difference_of_two_readings(self):
        (first, second) = d.steps(readings(STEP, QUIET))
        self.assertEqual((first['step-instructions'], first['instructions'], second['frames-submitted']), (900, 500, 0))

    def test_figures_are_medians_and_the_instructions_90th_percentiles(self):
        heavy = (5000, 1, 1, 4000, 9, 1, 2, 3, 1)
        f = d.figures(d.steps(readings(*[STEP] * 7, *[heavy] * 3)))
        self.assertEqual((f['step_instructions'], f['display_instructions'], f['display_conses'], f['layouts']), (900, 500, 7, 0))
        self.assertEqual((f['display_instructions_p90'], 'step_instructions_p90' in f), (4000, False))
        # The 90th percentile leaves out one step in twenty that stands out, not one in ten.
        calm = d.figures(d.steps(readings(*[STEP] * 9, heavy)))
        self.assertEqual((calm['display_instructions_p90'], d.quantile([1, 2, 3, 4], .5), d.quantile([1], .9)), (4000, 3, 1))
        self.assertEqual(d.figures(d.steps(readings(*[STEP] * 19, heavy)))['display_instructions_p90'], 500)

    def test_characters_fontified_are_taken_over_every_step(self):
        # A typing scenario: the line grows a character a step.  Leaving out
        # an odd step moves no figure the step's change alone decides.
        grown = [dict(r, **{'fontified-chars': 40 * i + i * (i + 1) // 2}) for i, r in enumerate(readings(*[STEP] * 6))]
        deltas = d.steps(grown)
        self.assertEqual([x['fontified-chars'] for x in deltas], [41, 42, 43, 44, 45, 46])
        kept = [x for i, x in enumerate(deltas) if i != 4]
        self.assertEqual((d.figures(deltas)['chars_fontified'], d.figures(kept, deltas)['chars_fontified']), (44, 44))
        self.assertEqual(d.figures(kept)['chars_fontified'], 43)

    def test_a_count_only_some_scenarios_keep_is_a_figure_where_kept(self):
        counted = [dict(r, **{'fontified-chars': 40 * i}) for i, r in enumerate(readings(STEP, STEP, STEP))]
        self.assertEqual(d.figures(d.steps(counted))['chars_fontified'], 40)
        self.assertNotIn('chars_fontified', d.figures(d.steps(readings(STEP, STEP))))


class Refusals(unittest.TestCase):
    def test_a_whole_measurement_is_not_refused(self):
        self.assertIsNone(d.refusal(PAINTS, {'readings': readings(STEP, STEP)}, 2))
        self.assertIsNone(d.refusal(IDLE, {'readings': readings(QUIET, QUIET)}, 2))

    def test_a_step_that_waited_is_refused(self):
        waited = {'readings': readings(STEP, STEP), 'waited': "a step's change or timer redisplayed: it waited"}
        self.assertIn('a step waited', d.refusal(PAINTS, waited, 2))
        self.assertIsNone(d.refusal(PAINTS, {'readings': readings(STEP, STEP), 'waited': None}, 2))

    def test_missing_steps_and_counters_are_refused(self):
        self.assertIn('2 readings for 2 steps', d.refusal(PAINTS, {'readings': readings(STEP)}, 2))
        blind = readings(STEP)
        blind[1]['instructions'] = None
        self.assertIn('no instruction counter', d.refusal(PAINTS, {'readings': blind}, 1))

    def test_a_step_the_trigger_found_current_is_no_odd_step(self):
        # Its timer left the frame as it was: the trigger ran no redisplay.
        self.assertIsNone(d.refusal(IDLE, {'readings': readings(QUIET, (300, 0, 0, 0, 0, 0, 0, 0, 0))}, 2))

    def test_a_step_of_two_redisplays_is_odd(self):
        twice = (600, 0, 2, 200, 0, 0, 4, 0, 0)
        self.assertEqual(d.odd_steps(IDLE, d.steps(readings(QUIET, twice, QUIET))), [1])

    def test_steps_that_each_run_two_redisplays_keep_their_rule(self):
        # Each step's own and the one after a timer it set off (jit-lock's).
        twice = (1500, 0, 2, 900, 9, 2, 2, 5, 1)
        self.assertEqual(d.odd_steps(PAINTS, d.steps(readings(twice, twice, twice))), [])
        thrice = (1500, 0, 3, 900, 9, 2, 2, 5, 1)
        self.assertEqual(d.odd_steps(PAINTS, d.steps(readings(twice, thrice, twice))), [1])
        # One fewer is no host's extra: the forced redisplay found the frame current.
        self.assertEqual(d.odd_steps(PAINTS, d.steps(readings(twice, STEP, twice))), [])
        self.assertEqual(d.figures(d.steps(readings(twice, twice)))['cycles'], 2)

    def test_a_scenario_paints_every_step_or_none(self):
        self.assertIn('steps [1] ran more redisplays than the others, or did not run them with a frame submitted',
                      d.refusal(PAINTS, {'readings': readings(STEP, QUIET)}, 2))
        self.assertIn('steps [1] ran more redisplays than the others, or did not run them with no frame submitted',
                      d.refusal(IDLE, {'readings': readings(QUIET, STEP)}, 2))

    def test_a_tenth_of_the_steps_may_be_odd(self):
        disturbed = {'readings': readings(*[QUIET] * 9, STEP)}
        self.assertIsNone(d.refusal(IDLE, disturbed, 10))
        # The figures are the rule-keeping steps': the painted one is in none.
        row = d.verdict(IDLE, disturbed, 10, {})
        self.assertEqual((row['odd'], row['figures']['frames_submitted'], row['figures']['display_instructions_p90']), ([9], 0, 100))
        self.assertEqual(len(row['steps']), 10)
        self.assertIn('steps [8, 9]', d.refusal(IDLE, {'readings': readings(*[QUIET] * 8, STEP, STEP)}, 10))


class Bars(unittest.TestCase):
    def setUp(self):
        self.result = {'readings': readings(STEP, STEP), 'chars': 10}
        self.bars = d.bars_of([d.verdict(PAINTS, self.result, 2, {})])['typed']

    def test_written_bars_pass_the_run_they_came_from(self):
        row = d.verdict(PAINTS, self.result, 2, {'typed': self.bars})
        self.assertEqual((row['status'], row['off']), ('PASS', []))
        self.assertEqual(d.overall([row]), 'PASS')

    def test_counts_are_held_as_measured_and_instructions_and_conses_with_a_margin(self):
        self.assertEqual((self.bars['cycles'], self.bars['windows_rebuilt'], self.bars['band_expansions'], self.bars['frames_submitted']),
                         (1, 1, 2, 1))
        self.assertEqual((self.bars['display_conses'], d.ceiling('display_conses', 7439), d.ceiling('layouts', 2)), (8, 8190, 2))
        self.assertEqual((self.bars['display_instructions'], self.bars['display_instructions_p90']), (550, 550))
        self.assertEqual((d.ceiling('step_instructions', 5_234_567), d.ceiling('step_instructions', 0)), (5_760_000, 0))
        self.assertEqual((d.ceiling('display_instructions', 900), d.ceiling('display_instructions', 999)), (990, 1100))

    def test_a_figure_over_its_bar_fails_by_name(self):
        row = d.verdict(PAINTS, self.result, 2, {'typed': {**self.bars, 'windows_rebuilt': 0, 'display_instructions': 499}})
        self.assertEqual(row['status'], 'FAIL')
        self.assertEqual(row['reason'], 'display_instructions 500, over 499; windows_rebuilt 1, over 0')

    def test_less_work_passes(self):
        cheaper = {**self.bars, 'windows_rebuilt': 2, 'display_instructions': 10**6,
                   'display_conses': 10**6, 'step_instructions': 10**6}
        row = d.verdict(PAINTS, self.result, 2, {'typed': cheaper})
        self.assertEqual((row['status'], row['off']), ('PASS', []))

    def test_a_recording_keeps_notes(self):
        old = {'typed': {'layouts': 3, 'layouts_note': 'why'}, 'other': {'layouts': 1}}
        self.assertEqual(d.rebarred(old, {'typed': {'layouts': 2}}),
                         {'typed': {'layouts': 2, 'layouts_note': 'why'}, 'other': {'layouts': 1}})

    def test_a_scenario_or_figure_without_a_bar_passes_and_is_reported(self):
        new = d.verdict(PAINTS, self.result, 2, {})
        self.assertEqual((new['status'], new['off']), ('PASS', []))
        self.assertIn(('layouts', 0), new['unbarred'])
        partial = {k: v for k, v in self.bars.items() if k != 'layouts'}
        row = d.verdict(PAINTS, self.result, 2, {'typed': partial})
        self.assertEqual((row['status'], row['unbarred']), ('PASS', [('layouts', 0)]))
        self.assertIn('typed · layouts 0, no bar yet', d.table([row]))
        unset = d.verdict(PAINTS, self.result, 2, {'typed': {**partial, 'layouts': None}})
        self.assertEqual((unset['status'], unset['unbarred']), ('PASS', [('layouts', 0)]))
        regressed = d.verdict(PAINTS, self.result, 2, {'typed': {**partial, 'windows_rebuilt': 0}})
        self.assertEqual(regressed['status'], 'FAIL')
        self.assertIn('typed · layouts 0, no bar yet', d.table([regressed]))

    def test_a_refused_measurement_fails_and_has_no_figures(self):
        row = d.verdict(PAINTS, {'readings': readings(STEP, QUIET)}, 2, {'typed': self.bars})
        self.assertEqual(row['status'], 'FAIL')
        self.assertNotIn('figures', row)
        self.assertEqual((d.overall([row]), d.overall([]), d.bars_of([row])), ('FAIL', 'FAIL', {}))

    def test_a_reported_figure_is_held_to_nothing_and_stays_reported(self):
        # A collection's whole step moves with the session's history (romacs#403).
        reported = {**self.bars, 'step_instructions': d.REPORTED}
        row = d.verdict(PAINTS, {**self.result, 'readings': readings((10**9, *STEP[1:]), STEP)}, 2, {'typed': reported})
        self.assertEqual((row['status'], row['off']), ('PASS', []))
        self.assertEqual(d.rebarred({'typed': reported}, {'typed': self.bars})['typed']['step_instructions'], d.REPORTED)

    def test_a_collection_above_its_baseline_is_a_figure_with_its_session(self):
        above = [dict(r, **{'above-instructions': 30 * i}) for i, r in enumerate(readings(STEP, STEP, STEP))]
        session = {'symbols': 73116, 'files': 578, 'loaded': ['subr']}
        row = d.verdict({'name': 'chat-collected', 'paints': False},
                        {'readings': [dict(r, **{'frames-submitted': 0}) for r in above], 'session': session}, 3, {})
        self.assertEqual((row['figures']['above_instructions'], row['session']), (30, session))
        self.assertIn('0.00M above its baseline · 73116 symbols, 578 files', d.table([row]))

    def test_a_collection_row_without_its_collections_or_baseline_is_refused(self):
        quiet = [dict(r, **{'frames-submitted': 0}) for r in readings(STEP, STEP)]
        collects = {'name': 'plain-collected', 'paints': False, 'collects': True}
        self.assertEqual(d.refusal(collects, {'readings': quiet}, 2), 'a step ran no full collection of its own')
        # The host's own collections count for nothing: the step's must run.
        host = [dict(r, collections=i) for i, r in enumerate(quiet)]
        self.assertEqual(d.refusal(collects, {'readings': host}, 2), 'a step ran no full collection of its own')
        collected = [dict(r, collected=i) for i, r in enumerate(quiet)]
        self.assertIsNone(d.refusal(collects, {'readings': collected}, 2))
        based = {**collects, 'name': 'chat-collected', 'baseline': True}
        self.assertEqual(d.refusal(based, {'readings': collected}, 2), 'no baseline was measured: no collection above it is counted')
        # A collection that costs the baseline's exactly adds nothing, and passes.
        above = [dict(r, **{'above-instructions': 0}) for r in collected]
        self.assertIsNone(d.refusal(based, {'readings': above}, 2))

    def test_a_barred_figure_left_unmeasured_fails(self):
        # A row whose baseline was never declared measures no above figure:
        # its bar still holds one, and it fails.
        row = d.verdict(PAINTS, self.result, 2, {'typed': {**self.bars, 'above_instructions': 100}})
        self.assertEqual((row['status'], row['reason']), ('FAIL', 'above_instructions not measured, its bar 100'))

    def test_a_refused_row_keeps_its_session(self):
        session = {'symbols': 1, 'files': 2, 'loaded': ['subr']}
        row = d.verdict(PAINTS, {'readings': readings(STEP, QUIET), 'session': session}, 2, {})
        self.assertEqual((row['status'], row['session']), ('FAIL', session))

    def test_the_table_shows_figures_or_the_reason(self):
        text = d.table([d.verdict(PAINTS, self.result, 2, {'typed': self.bars}), d.verdict(IDLE, {'readings': []}, 2, {})])
        self.assertIn('| typed | 0.00M | 0.00M | 0.00M | 7 | 1 | 2 | 0 | 1 | 1 | 1 | PASS |', text)
        self.assertIn('| idle | - | - | - | - | - | - | - | - | - | - | FAIL — 0 readings for 2 steps |', text)


class ReadBars(unittest.TestCase):
    def test_no_bars_file_holds_nothing(self):
        self.assertEqual(d.read_bars(None, False), {})
        self.assertEqual(d.read_bars(None, True), {})

    def test_a_given_bars_file_is_held(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / 'bars.json'
            self.assertEqual(d.read_bars(path, True), {}, 'a writer starts a new file')
            with self.assertRaises(FileNotFoundError):
                d.read_bars(path, False)
            path.write_text('{"typed": {"layouts": 1}}\n')
            self.assertEqual(d.read_bars(path, False), {'typed': {'layouts': 1}})

    def test_both_clis_run_without_committed_bars(self):
        for filename in ('display_stages_live.py', 'render_stages_live.py'):
            with self.subTest(script=filename), tempfile.TemporaryDirectory() as temp:
                output = Path(temp) / 'output'
                subprocess.run([sys.executable, '-B', str(d.HERE / filename), '--binary', str(Path(temp) / 'missing'),
                                '--output', str(output), '--timeout', '5'],
                               cwd=d.HERE, env={**os.environ, 'PYTHONPATH': str(d.HERE)}, capture_output=True, text=True)
                report = json.loads((output / 'report.json').read_text())
                self.assertIsNone(report['bars'])
                self.assertNotIn('bars', report.get('error', ''))


class BarWriters(unittest.TestCase):
    def setUp(self):
        clean = {key: value for key, value in os.environ.items()
                 if key not in ('GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE')}
        patcher = patch.dict(os.environ, clean, clear=True)
        patcher.start()
        self.addCleanup(patcher.stop)

    def test_both_clis_refuse_bar_writes_on_a_topic_before_running(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            subprocess.run(['git', 'init', '-qb', 'topic', temp], check=True)
            for filename in ('display_stages_live.py', 'render_stages_live.py'):
                script = root / filename
                script.write_bytes((d.HERE / filename).read_bytes())
            beta = root / 'beta'
            subprocess.run(['git', 'init', '-qb', 'beta', str(beta)], check=True)
            env = {**os.environ, 'PYTHONPATH': str(d.HERE), 'ROMACS_TRUNK_JOB': '0',
                   'GIT_DIR': str(beta / '.git'), 'GIT_WORK_TREE': str(beta)}
            output, bars = root / 'output', root / 'bars.json'
            for script in root.glob('*.py'):
                with self.subTest(script=script):
                    result = subprocess.run([sys.executable, '-B', str(script), '--binary', '/missing',
                                             '--output', str(output), '--write-bars', str(bars)],
                                            cwd=d.HERE, env=env, capture_output=True, text=True)
                    self.assertEqual(result.returncode, 2, result.stderr)
                    self.assertIn('--write-bars requires beta or ROMACS_TRUNK_JOB=1', result.stderr)
                    self.assertFalse(output.exists())
                    self.assertFalse(bars.exists())

    def test_beta_and_explicit_trunk_job_are_admitted(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            subprocess.run(['git', 'init', '-qb', 'beta', temp], check=True)
            with patch.dict(os.environ, {'ROMACS_TRUNK_JOB': '0'}):
                self.assertTrue(d.bar_writer_allowed(root))
            with patch.dict(os.environ, {'ROMACS_TRUNK_JOB': '1'}):
                self.assertTrue(d.bar_writer_allowed(root / 'not-a-checkout'))


if __name__ == '__main__':
    unittest.main()
