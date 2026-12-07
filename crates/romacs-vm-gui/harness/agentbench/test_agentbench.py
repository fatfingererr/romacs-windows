"""agentbench's pure parts: grading, transcripts, tables, the fixture server.

    python3 -B -m unittest crates/romacs-vm-gui/harness/agentbench/test_agentbench.py
"""
import json
from pathlib import Path
import sys
import unittest
import urllib.parse
import urllib.request

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

from fixture_server import FixtureServer  # noqa: E402
import report  # noqa: E402
import tasks_lib  # noqa: E402
import transcript  # noqa: E402


def task(assertions, start='fixture:a.html', answer=None):
    return {'id': 't', 'prompt': 'Do it at fixture:b.html.', 'start': start, 'answer': answer or {},
            'check': {'all': assertions}}


class Grading(unittest.TestCase):
    def test_kinds(self):
        answer = {'v': '1.2.3', 'n': 42, 'xs': ['b', 'a'], 'deep': {'t': 'Ada'}, 'flag': True}
        cases = [({'kind': 'exact', 'field': 'deep.t', 'expected': 'Ada'}, True),
                 ({'kind': 'exact', 'field': 'deep.t', 'expected': 'ada'}, False),
                 ({'kind': 'exact', 'field': 'deep.t', 'expected': 'ada', 'case_insensitive': True}, True),
                 ({'kind': 'exact', 'field': 'n', 'expected': '42'}, False),
                 ({'kind': 'exact', 'field': 'flag', 'expected': 1}, False),
                 ({'kind': 'regex', 'field': 'v', 'pattern': '^\\d+\\.\\d+\\.\\d+$'}, True),
                 ({'kind': 'regex', 'field': 'deep.t', 'pattern': '^ADA$', 'flags': 'i'}, True),
                 ({'kind': 'range', 'field': 'n', 'min': 40, 'max': 41}, False),
                 ({'kind': 'range', 'field': 'n', 'min': 42, 'max': 42}, True),
                 ({'kind': 'set', 'field': 'xs', 'expected': ['a', 'b']}, True),
                 ({'kind': 'set', 'field': 'xs', 'expected': ['a']}, False),
                 ({'kind': 'exact', 'field': 'missing', 'expected': 1}, False)]
        for check, want in cases:
            self.assertEqual(tasks_lib.grade(task([check]), answer, [])[0], want, check)

    def test_all_must_pass(self):
        checks = [{'kind': 'exact', 'field': 'a', 'expected': 1}, {'kind': 'exact', 'field': 'b', 'expected': 2}]
        self.assertFalse(tasks_lib.grade(task(checks), {'a': 1, 'b': 3}, [])[0])
        self.assertTrue(tasks_lib.grade(task(checks), {'a': 1, 'b': 2}, [])[0])
        self.assertEqual(tasks_lib.grade(task(checks), None, []), (False, 'no answer'))

    def test_schema(self):
        schema = {'type': 'object', 'properties': {'n': {'type': 'integer'}, 'xs': {'type': 'array', 'items': {'type': 'string'}}},
                  'required': ['n'], 'additionalProperties': False}
        self.assertTrue(tasks_lib.grade(task([], answer=schema), {'n': 1, 'xs': ['a']}, [])[0])
        for bad in ({'n': 1.5}, {'n': True}, {}, {'n': 1, 'other': 2}, {'n': 1, 'xs': [3]}):
            self.assertFalse(tasks_lib.grade(task([], answer=schema), bad, [])[0], bad)

    def test_log(self):
        events = [{'event': 'dialog', 'step': 'a', 'accepted': False}, {'event': 'other'},
                  {'event': 'dialog', 'step': 'b', 'value': {'x': 1, 'y': 2}}]
        def log(how, want):
            return tasks_lib.grade(task([{'kind': 'log', 'filter': {'event': 'dialog'}, 'assert': {how: want}}]), {}, events)[0]
        self.assertTrue(log('sequence', [{'step': 'a'}, {'step': 'b', 'value': {'x': 1}}]))
        self.assertFalse(log('sequence', [{'step': 'a'}]))  # exact length
        self.assertFalse(log('sequence', [{'step': 'b'}, {'step': 'a'}]))
        self.assertTrue(log('contains', {'accepted': False}))
        self.assertFalse(log('contains', {'accepted': 0}))
        self.assertTrue(log('none', {'step': 'c'}))
        self.assertFalse(log('none', {'step': 'a'}))
        self.assertTrue(log('field_equals', {'index': -1, 'field': 'value.y', 'expected': 2}))
        self.assertFalse(log('field_equals', {'index': 5, 'field': 'step', 'expected': 'a'}))

    def test_unknown_kind_refused(self, ):
        with self.assertRaises(ValueError):
            tasks_lib.grade(task([{'kind': 'log', 'assert': {'fuzzy': 1}}]), {}, [])

    def test_prompt_resolves_fixtures(self):
        text = tasks_lib.prompt(task([]), 'http://127.0.0.1:9')
        self.assertIn('Do it at http://127.0.0.1:9/b.html.', text)
        self.assertIn('Start at: http://127.0.0.1:9/a.html', text)
        self.assertIn('Start at: https://x.org/', tasks_lib.prompt(task([], 'https://x.org/'), 'b'))

    def test_sets_load(self):
        for directory, count in (('tasks', 15), ('tasks/pilot', 7)):
            tasks = tasks_lib.load(HERE / directory)
            self.assertEqual(len(tasks), count)
            for t in tasks:
                if t['start'].startswith('fixture:'):
                    self.assertTrue((HERE / directory / 'fixtures' / t['start'][8:]).exists(), t['id'])


class Transcript(unittest.TestCase):
    def test_parse(self):
        lines = [json.dumps(e) for e in [
            {'type': 'system', 'subtype': 'init', 'tools': ['mcp__romacs__browser_open', 'StructuredOutput']},
            {'type': 'assistant', 'message': {'content': [
                {'type': 'tool_use', 'name': 'mcp__romacs__browser_open', 'input': {}},
                {'type': 'tool_use', 'name': 'mcp__romacs__browser_eval', 'input': {}}]}},
            {'type': 'assistant', 'message': {'content': [
                {'type': 'tool_use', 'name': 'StructuredOutput', 'input': {'title': 'Ada'}}]}},
            {'type': 'result', 'num_turns': 3, 'total_cost_usd': 0.01, 'duration_ms': 900,
             'usage': {'input_tokens': 5, 'cache_read_input_tokens': 100, 'cache_creation_input_tokens': 10,
                       'output_tokens': 7}}]] + ['not json']
        got = transcript.parse(lines)
        self.assertEqual((got['calls'], got['escape_calls'], got['turns'], got['in_tok'], got['out_tok']),
                         (2, 1, 3, 115, 7))
        self.assertEqual(got['answer'], {'title': 'Ada'})
        self.assertEqual(got['by_tool'], {'browser_open': 1, 'browser_eval': 1})

    def test_answer_from_text(self):
        result = {'type': 'result', 'result': 'done: {"a": 1} and then {"b": {"c": 2}}'}
        self.assertEqual(transcript.parse([json.dumps(result)])['answer'], {'b': {'c': 2}})
        self.assertIsNone(transcript.parse([])['answer'])

    def test_escapes(self):
        names = ['browser_eval', 'browser_cdp', 'browser_evaluate', 'browser_run_code_unsafe', 'evaluate_script',
                 'browser_click', 'take_snapshot']
        self.assertEqual(transcript.escapes(names), sorted(names[:5]))


def session(arm, task, status='ok', **figures):
    base = {'model': 'm', 'arm': arm, 'task': task, 'status': status, 'why': 'x', 'calls': 2, 'turns': 3,
            'wall': 10, 'load': 1, 'in_tok': 1000, 'out_tok': 100, 'cost': 0.1, 'escape_calls': 0}
    return {**base, **figures}


class Tables(unittest.TestCase):
    def data(self):
        sessions = [session('romacs', 'a', calls=2), session('romacs', 'a', calls=4),
                    session('playwright', 'a', calls=5), session('playwright', 'a', 'wrong', calls=1),
                    session('romacs', 'b', 'timeout'), session('playwright', 'b', wall=99, load=20)]
        meta = {'commit': 'c' * 40, 'tasks': ['a', 'b'], 'models': ['m'], 'runs': 2, 'max_load': 8,
                'arms': {'romacs': {}, 'playwright': {}}}
        return {'meta': meta, 'sessions': sessions}

    def test_medians_over_successes(self):
        table = report.cells(self.data())
        self.assertEqual(table[('m', 'a', 'romacs')]['calls'], 3)
        self.assertEqual(table[('m', 'a', 'playwright')]['calls'], 5)  # the wrong fast run left out
        self.assertEqual((table[('m', 'a', 'playwright')]['ok'], table[('m', 'a', 'playwright')]['n']), (1, 2))
        self.assertIsNone(table[('m', 'b', 'playwright')]['wall'])  # over max load

    def test_wins_on_common_tasks(self):
        sums, common = report.suite(self.data(), 'm')
        self.assertEqual(common, ['a'])
        self.assertEqual((sums['romacs']['calls'], sums['playwright']['calls']), (3, 5))
        self.assertIn('**3**', report.wins(self.data()))

    def test_full_lists_losses_and_failures(self):
        text = report.full(self.data())
        self.assertIn('* b: solved 0/1, Playwright MCP 1/1', text)
        self.assertIn('| None | m | a | Playwright MCP | wrong |', text)
        self.assertIn('| None | m | b | Romacs | timeout |', text)


class Server(unittest.TestCase):
    def test_contract(self):
        server = FixtureServer(HERE / 'tasks/fixtures')
        server.meta_dir = '/tmp/x'
        try:
            self.assertIn('benchLog', urllib.request.urlopen(server.base + '/log.js').read().decode())
            self.assertEqual(json.load(urllib.request.urlopen(server.base + '/meta')), {'fixtureDir': '/tmp/x'})
            request = urllib.request.Request(server.base + '/log', json.dumps({'event': 'e', 'k': 1}).encode(),
                                             {'Content-Type': 'application/json'})
            self.assertEqual(json.load(urllib.request.urlopen(request)), {'ok': True})
            body = urllib.parse.urlencode([('name', 'Ada'), ('t', 'a'), ('t', 'b')]).encode()
            echoed = urllib.request.urlopen(server.base + '/echo', body).read().decode()
            self.assertIn('<pre id="echo-json">', echoed)
            self.assertIn('&quot;received&quot;', echoed)
            self.assertEqual(server.take(), [{'event': 'e', 'k': 1},
                                             {'event': 'echo', 'form': {'name': 'Ada', 't': ['a', 'b']}}])
            self.assertEqual(server.take(), [])
        finally:
            server.close()


if __name__ == '__main__':
    unittest.main()
