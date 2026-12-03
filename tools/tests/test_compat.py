"""tools/compat: the comparison and the ERT protocol reading."""
import copy
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'tools/lib'))
import compat_compare  # noqa: E402
import compat_ert  # noqa: E402

STATE = {'buffers': [{'name': 'text.txt', 'hash': 'a', 'point': 3}], 'kill': 'x', 'echo': None}


def run_record():
    return {
        'sha256': '0' * 64, 'tree_commit': 'c',
        'ert': {
            'units': {
                'pkg': {'part': 'packages', 'files': ['test/pkg-tests.el']},
                'lib': {'part': 'packages', 'files': [], 'require': 'lib'},
                'gnu:lisp/simple-tests.el': {'part': 'interface', 'files': ['test/gnu/test/lisp/simple-tests.el']},
            },
            'files': {
                'test/pkg-tests.el': {'status': 'pass', 'tests': {'t1': 'passed', 't2': 'failed'}},
                'test/gnu/test/lisp/simple-tests.el': {'status': 'pass', 'tests': {'s1': 'passed', 's2': 'passed'}},
            },
            'loads': {'lib': {'loaded': True}},
        },
        'journeys': {
            'wayland:pkg-view': {'runs': [STATE, STATE], 'error': None, 'package': 'pkg'},
            'wayland:type-text': {'runs': [STATE, STATE], 'error': None},
            'wayland:wobbly': {'runs': [STATE, dict(STATE, kill='y')], 'error': None},
        },
    }


class CompareTest(unittest.TestCase):
    def test_base_against_itself_misses_nothing(self):
        base = run_record()
        result = compat_compare.compare(base, copy.deepcopy(base))
        self.assertTrue(all(u['passed'] for u in result['packages']))
        self.assertEqual(result['suite_misses'], [])
        verdicts = {j['journey']: j['verdict'] for j in result['journeys']}
        self.assertEqual(verdicts, {'wayland:type-text': 'pass', 'wayland:wobbly': 'base-flaky'})
        text = compat_compare.render(result)
        self.assertIn('packages: 2/2 units pass (100.0%)', text)
        self.assertIn('interface journeys: 1/1 pass (100.0%)', text)
        self.assertIn('interface suites: 2/2', text)
        self.assertNotIn('MISS', text)

    def test_planted_differences_are_named(self):
        base, cand = run_record(), run_record()
        cand['ert']['files']['test/pkg-tests.el']['tests']['t1'] = 'failed'
        cand['ert']['files']['test/gnu/test/lisp/simple-tests.el']['tests']['s2'] = 'skipped'
        cand['ert']['loads']['lib'] = {'loaded': False}
        cand['journeys']['wayland:type-text']['runs'] = [dict(STATE, kill='z')] * 2
        cand['journeys']['wayland:pkg-view']['runs'] = [STATE, dict(STATE, echo='hi')]
        text = compat_compare.render(compat_compare.compare(base, cand))
        self.assertIn('packages: 0/2', text)
        self.assertIn('test/pkg-tests.el: t1: failed', text)
        self.assertIn("(require 'lib) fails", text)
        self.assertIn('journey wayland:pkg-view: flaky on the candidate', text)
        self.assertIn("MISS journey wayland:type-text: .kill: 'x' -> 'z'", text)
        self.assertIn('MISS suite test test/gnu/test/lisp/simple-tests.el: s2: skipped', text)
        self.assertIn('interface suites: 1/2', text)

    def test_runs_of_the_journeys_alone_compare(self):
        base = run_record()
        del base['ert']
        text = compat_compare.render(compat_compare.compare(base, copy.deepcopy(base)))
        self.assertIn('interface journeys: 1/1 pass (100.0%)', text)

    def test_a_test_the_baseline_failed_is_not_owed(self):
        base, cand = run_record(), run_record()
        cand['ert']['files']['test/pkg-tests.el']['tests'].pop('t2')
        result = compat_compare.compare(base, cand)
        self.assertTrue(next(u for u in result['packages'] if u['unit'] == 'pkg')['passed'])


class OutcomesTest(unittest.TestCase):
    def test_protocol_rows_and_missing_results(self):
        output = '\n'.join([
            'noise',
            'ERT-SCOREBOARD {"event": "selected", "names": ["a", "b", "c"]}',
            'ERT-SCOREBOARD {"event": "started", "test": "a"}',
            'ERT-SCOREBOARD {"event": "result", "test": "a", "outcome": "passed", "as_expected": true}',
            'ERT-SCOREBOARD {"event": "result", "test": "b", "outcome": "skipped", "as_expected": true}',
            'ERT-SCOREBOARD garbled',
        ])
        self.assertEqual(compat_ert.outcomes(output), {'a': 'passed', 'b': 'skipped', 'c': 'missing'})


class KeysTest(unittest.TestCase):
    def setUp(self):
        sys.path.insert(0, str(ROOT / 'crates/romacs-vm-gui/harness/compat'))
        import journeys_live
        self.groups = journeys_live.groups

    def test_kbd_notation(self):
        self.assertEqual(self.groups('C-x 2'), [['-M', 'ctrl', 'x', '-m', 'ctrl'], ['2']])
        self.assertEqual(self.groups('M-DEL <f3> S-<right>'),
                         [['-M', 'alt', '-k', 'BackSpace', '-m', 'alt'], ['-k', 'F3'],
                          ['-M', 'shift', '-k', 'Right', '-m', 'shift']])
        self.assertEqual(self.groups('C-M-% RET'),
                         [['-M', 'ctrl', '-M', 'alt', '%', '-m', 'alt', '-m', 'ctrl'], ['-k', 'Return']])
        self.assertEqual(self.groups('"Hello world"'), [['Hello world']])
        self.assertEqual(self.groups('what n'), [['what'], ['n']])


if __name__ == '__main__':
    unittest.main()
