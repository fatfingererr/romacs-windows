"""harness_logs.py, replay_harness.py and agent_fixture.py's drivers: the
logs are where and what their harness's history reader takes, a session's
stream says what its log says, the replay prints a turn a prompt, and it
answers what Romacs's drivers send."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import agent_fixture  # noqa: E402
import harness_logs  # noqa: E402


def texts(transcript):
    """The replies' text in a Claude TRANSCRIPT's lines."""
    return [block['text'] for line in transcript if line['type'] == 'assistant'
            for block in line['message']['content'] if block['type'] == 'text']


class Logs(unittest.TestCase):
    def setUp(self):
        self.where = tempfile.TemporaryDirectory()
        self.home = Path(self.where.name)

    def tearDown(self):
        self.where.cleanup()

    def test_each_harness_writes_its_own_layout_at_about_the_size_asked(self):
        made = harness_logs.generate(self.home, [.3, .3], {'claude': 1, 'codex': 1}, streams=self.home / 'streams')
        claude, codex = made
        self.assertRegex(claude['path'], r'/\.claude/projects/[^/]+/[0-9a-f-]+\.jsonl$')
        self.assertRegex(codex['path'], r'/\.codex/sessions/\d{4}/\d\d/\d\d/rollout-[0-9T-]+-[0-9a-f-]+\.jsonl$')
        for session in made:
            size = Path(session['path']).stat().st_size
            self.assertTrue(.25e6 < size < .4e6, f"{session['harness']}: {size}")
        first = json.loads(Path(codex['path']).read_text().splitlines()[0])
        self.assertEqual((first['type'], first['payload']['id']), ('session_meta', codex['id']))

    def test_a_claude_stream_says_what_its_transcript_says(self):
        [session] = harness_logs.generate(self.home, [.05], {'claude': 1}, streams=self.home / 'streams')
        transcript = [json.loads(line) for line in Path(session['path']).read_text().splitlines()]
        turns = [json.loads(line) for line in Path(session['stream']).read_text().splitlines()]
        self.assertEqual(len(turns), session['turns'])
        prompts = [line['message']['content'] for line in transcript
                   if line['type'] == 'user' and isinstance(line['message']['content'], str)]
        self.assertEqual(prompts, [turn['prompt'] for turn in turns])
        replies = texts(transcript)
        streamed = [next(json.loads(l)['result'] for l in turn['lines'] if json.loads(l)['type'] == 'result')
                    for turn in turns]
        self.assertEqual(replies, streamed)
        init = json.loads(turns[0]['lines'][0])
        self.assertEqual((init['type'], init['subtype'], init['session_id']), ('system', 'init', session['id']))

    def test_a_claude_transcript_is_one_chain_through_its_compactions(self):
        with mock.patch.object(harness_logs, 'COMPACT_EVERY', 3):
            [session] = harness_logs.generate(self.home, [2], {'claude': 1})
        lines = [line for line in map(json.loads, Path(session['path']).read_text().splitlines()) if 'uuid' in line]
        self.assertEqual((lines[0]['attachment']['type'], lines[0]['parentUuid']), ('skill_listing', None),
                         'the skills\' list is the root')
        boundaries = 0
        for before, line in zip(lines, lines[1:]):
            if line.get('subtype') == 'compact_boundary':
                boundaries += 1
                self.assertEqual((line['parentUuid'], line['logicalParentUuid']), (None, before['uuid']))
            else:
                self.assertEqual(line['parentUuid'], before['uuid'], line['uuid'])
        self.assertEqual(boundaries, (session['turns'] - 1) // 3)
        calls = {item['id']: line['uuid'] for line in lines if line['type'] == 'assistant'
                 for item in line['message']['content'] if item['type'] == 'tool_use'}
        for line in lines:
            content = line.get('message', {}).get('content')
            if isinstance(content, list) and content[0].get('type') == 'tool_result':
                self.assertEqual(line['parentUuid'], calls[content[0]['tool_use_id']], 'its call\'s line')
                self.assertEqual(line['sourceToolAssistantUUID'], line['parentUuid'])

    def test_a_claude_transcript_shows_about_six_percent_of_its_bytes(self):
        [session] = harness_logs.generate(self.home, [3], {'claude': 1})
        lines = Path(session['path']).read_text().splitlines()
        shown = sum(len(line) for line in lines if json.loads(line)['type'] in ('user', 'assistant'))
        self.assertAlmostEqual(shown / sum(map(len, lines)), .057, delta=.01)
        blocks = [json.loads(line)['message'] for line in lines if json.loads(line)['type'] == 'assistant']
        self.assertTrue(all(len(block['content']) == 1 for block in blocks), 'a line a block')
        self.assertEqual(blocks[0]['id'], blocks[1]['id'], 'a message\'s blocks share its id')

    def test_harnesses_are_spread_in_the_mix_proportions(self):
        order = harness_logs.harnesses(1494, {'claude': 761, 'codex': 415})
        self.assertEqual((order.count('claude'), order.count('codex')), (967, 527))
        for start in range(0, 1494 - 100, 100):
            self.assertAlmostEqual(order[start:start + 100].count('codex'), 35, delta=2)

    def test_a_codex_stream_says_what_its_rollout_says(self):
        [session] = harness_logs.generate(self.home, [.05], {'codex': 1}, streams=self.home / 'streams')
        rollout = [json.loads(line) for line in Path(session['path']).read_text().splitlines()]
        replies = [line['payload']['content'][0]['text'] for line in rollout
                   if line['type'] == 'response_item' and line['payload'].get('role') == 'assistant']
        rows = [json.loads(line) for line in Path(session['stream']).read_text().splitlines()]
        answers, turns = rows[0]['answers'], rows[1:]
        self.assertEqual(answers['thread/start']['result']['thread']['id'], session['id'])
        self.assertEqual(len(turns), session['turns'])
        streamed = []
        for turn in turns:
            notes = [json.loads(line) for line in turn['lines']]
            streamed += [n['params']['item']['text'] for n in notes
                         if n['method'] == 'item/completed' and n['params']['item']['type'] == 'agentMessage']
            self.assertEqual(notes[-1]['params']['turn']['id'], turn['answer']['turn']['id'])
        self.assertEqual(replies, streamed)

    def test_a_mark_is_the_last_turns_reply_in_both(self):
        [session] = harness_logs.generate(self.home, [.05], {'claude': 1}, streams=self.home / 'streams', mark='MARK-1')
        transcript = [json.loads(line) for line in Path(session['path']).read_text().splitlines()]
        replies = texts(transcript)
        self.assertEqual(replies[-1], 'MARK-1')
        self.assertNotIn('MARK-1', replies[:-1])
        turns = [json.loads(line) for line in Path(session['stream']).read_text().splitlines()]
        self.assertEqual(len(turns), len(replies))
        last = [json.loads(l) for l in turns[-1]['lines']]
        self.assertEqual(next(l['result'] for l in last if l['type'] == 'result'), 'MARK-1')
        unmarked = harness_logs.generate(self.home / 'b', [.05], {'claude': 1})[0]
        plain = [json.loads(line).get('message') for line in Path(unmarked['path']).read_text().splitlines()]
        self.assertEqual(plain, [line.get('message') for line in transcript][:len(plain)],
                         'the turns before the mark are the unmarked ones')

    def test_the_replay_prints_a_turn_for_each_prompt_and_ends_after_the_last(self):
        [session] = harness_logs.generate(self.home, [.05], {'claude': 1}, streams=self.home / 'streams')
        turns = session['turns']
        done = subprocess.run([sys.executable, str(HERE / 'replay_harness.py'), session['stream']],
                              input='{"type":"user"}\n' * (turns + 2), capture_output=True, text=True, timeout=30)
        self.assertEqual(done.returncode, 0)
        results = [line for line in done.stdout.splitlines() if json.loads(line)['type'] == 'result']
        self.assertEqual(len(results), turns, 'one result a prompt, none past the last turn')
        short = subprocess.run([sys.executable, str(HERE / 'replay_harness.py'), session['stream']],
                               input='{"type":"user"}\n', capture_output=True, text=True, timeout=30)
        self.assertEqual(sum(json.loads(l)['type'] == 'result' for l in short.stdout.splitlines()), 1,
                         'stdin closed: it stops')

    def test_a_live_stream_is_one_long_turn_paced_by_its_environment(self):
        stream = self.home / 'live.jsonl'
        lines = harness_logs.live_stream(stream, 'live', str(self.home), 2)
        [turn] = [json.loads(line) for line in stream.read_text().splitlines()]
        types = [json.loads(line)['type'] for line in turn['lines']]
        self.assertEqual((len(types), types.count('result'), types[-1]), (lines, 1, 'result'))
        env = dict(os.environ, REPLAY_HARNESS_STREAM=str(stream), REPLAY_HARNESS_PACE='0.001')
        done = subprocess.run([sys.executable, str(HERE / 'replay_harness.py'), '-p', '--verbose'], env=env,
                              input='{"type":"user"}\n', capture_output=True, text=True, timeout=60)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(len(done.stdout.splitlines()), lines, "Claude's arguments ignored, the stream from the environment")


class Drivers(unittest.TestCase):
    """agent_fixture's drivers against the replay, the supervisor left out:
    each turn's prompt reaches it and its whole turn comes back."""

    def drive(self, harness):
        with tempfile.TemporaryDirectory() as where:
            [made] = harness_logs.generate(Path(where), [.05], {harness: 1}, streams=Path(where) / 'streams')
            prompts = [row['prompt'] for row in map(json.loads, Path(made['stream']).read_text().splitlines())
                       if 'prompt' in row]
            replay = subprocess.Popen([sys.executable, str(HERE / 'replay_harness.py'), made['stream']],
                                      stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
            sent, seen = [], []

            def send(line):
                sent.append(line)
                replay.stdin.write(json.dumps(line) + '\n')
                replay.stdin.flush()

            def records():
                for line in replay.stdout:
                    seen.append(json.loads(line))
                    yield {'out': seen[-1]}
            agent_fixture.DRIVERS[harness](send, records(), prompts, made)
            replay.stdin.close()
            rest = [json.loads(line) for line in replay.stdout]
            replay.stdout.close()
            self.assertEqual(replay.wait(timeout=30), 0)
            self.assertEqual(rest, [], 'nothing printed past the last turn waited for')
            return made, prompts, sent, seen

    def test_claude_gets_a_prompt_a_turn(self):
        made, prompts, sent, seen = self.drive('claude')
        self.assertEqual([line['message']['content'] for line in sent], prompts)
        self.assertEqual(sum(out['type'] == 'result' for out in seen), made['turns'])

    def test_codex_starts_as_romacs_starts_it_then_a_turn_a_prompt(self):
        made, prompts, sent, seen = self.drive('codex')
        self.assertEqual([line['method'] for line in sent[:3]], ['initialize', 'initialized', 'thread/start'])
        self.assertEqual([line['params']['input'][0]['text'] for line in sent[3:]], prompts)
        answered = {out['id']: out['result'] for out in seen if 'id' in out}
        self.assertEqual(sorted(answered), sorted(line['id'] for line in sent if 'id' in line))
        self.assertEqual(answered['thread/start:2']['thread']['id'], made['id'])
        self.assertEqual(sum(out.get('method') == 'turn/completed' for out in seen), made['turns'])


class Ensure(unittest.TestCase):
    def setUp(self):
        self.where = tempfile.TemporaryDirectory()
        self.cache = Path(self.where.name)

    def tearDown(self):
        self.where.cleanup()

    def ensure(self):
        def run(home, *_, **__):
            harness_logs.generate(home, [.05], {'claude': 1})
            (home / '.local/state/romacs/agents/x').mkdir(parents=True)
            (home / '.local/state/romacs/agents/x/journal.jsonl').write_text('{}\n')
        with mock.patch.object(agent_fixture, 'run', side_effect=run) as ran, \
             mock.patch.object(agent_fixture, 'migrate', return_value='migrated 1\n') as migrated:
            home = agent_fixture.ensure(self.cache, 'host', 'staged', lambda h: {}, [.05], 2, {'claude': 1})
        return home, ran.call_count, migrated.call_count

    def test_a_stopped_migration_goes_on_and_a_stopped_run_starts_anew(self):
        home, ran, migrated = self.ensure()
        self.assertEqual((ran, migrated), (1, 1))
        done = json.loads((home / '.done').read_text())
        self.assertEqual((done['sessions'], done['with_records'], done['by_harness']), (2, 1, {'claude': 1}))
        (home / '.done').unlink()
        self.assertEqual(self.ensure()[1:], (0, 1), 'a run marked .ran is migrated on, not run again')
        (home / '.done').unlink()
        (home / '.ran').unlink()
        self.assertEqual(self.ensure()[1:], (1, 1), 'an unmarked one is made anew')
        self.assertEqual(self.ensure()[1:], (0, 0), 'a done one is taken as it is')


if __name__ == '__main__':
    unittest.main()
