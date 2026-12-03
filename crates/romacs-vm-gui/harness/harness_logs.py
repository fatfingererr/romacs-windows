"""Synthetic harness logs, each in its harness's own format, for the
scoreboard's agent fixtures: generated, seeded, never a real transcript.

  claude  Claude Code's project transcript, CONFIG/projects/SLUG/ID.jsonl:
          `user' lines (a prompt, or a tool's result), `assistant' lines
          (a line a block: text, a tool call), as
          romacs-agent-claude-history.el reads, among the lines a reader
          does not show (attachments, a model call's request), sized as a
          real log's so shown text is about 6% of the bytes.
  codex   Codex's rollout, CONFIG/sessions/YYYY/MM/DD/rollout-STAMP-ID.jsonl:
          `session_meta', `turn_context', `event_msg' (the prompt, token
          counts, the task's end) and `response_item' (messages, a call and
          its output), as romacs-agent-codex-history.el reads.

Each session is turns of a prompt, a reply in text, a tool call and its
output, until the file holds the megabytes asked, to within a tenth or
200 KB, whichever is less (a turn that would pass that is left out).
`generate' writes a store of them: sizes from a list, harnesses spread in
a mix's proportions.  Beside each log, the session as its harness printed
it to Romacs (`claude -p --output-format stream-json', `codex
app-server''s JSON-RPC), for replay_harness.py to print again.
"""
import datetime
import json
from pathlib import Path
import random

WORDS = ('the build passed and the next check reads the saved state before it writes the report '
         'while the parser keeps each node it can reuse and the cache holds the previous result').split()
EPOCH = datetime.datetime(2026, 11, 1, tzinfo=datetime.timezone.utc)


def words(rng, low, high):
    return ' '.join(rng.choices(WORDS, k=rng.randint(low, high)))


def output(rng):
    return '\n'.join(words(rng, 12, 12) for _ in range(min(4000, int(rng.lognormvariate(3.5, 1.3)))))


def stamp(seconds):
    return (EPOCH + datetime.timedelta(seconds=seconds)).isoformat(timespec='milliseconds').replace('+00:00', 'Z')


def dumps(value):
    return json.dumps(value, separators=(',', ':'))


MODEL = 'claude-opus-5-5'


def claude_parts(rng, n, mark=None):
    """Turn N's parts, drawn from RNG: the prompt, the reply in the pieces
    it streamed in, the tool call's id and its output.  With MARK, the
    reply is MARK alone, the output short (the drawing is the same)."""
    parts = {'prompt': words(rng, 8, 60), 'call': f'toolu_{n:06d}', 'message': f'msg_{n:06d}',
             'pieces': [words(rng, 2, 9) + ' ' for _ in range(max(1, int(rng.lognormvariate(4.8, .8))))],
             'output': output(rng)}
    return dict(parts, pieces=[mark], output='ok') if mark else parts


def claude_blocks(parts):
    """The assistant message of a turn's PARTS as Claude Code keeps it: a
    line a content block, the text's then the tool call's, one message."""
    message = {'id': parts['message'], 'role': 'assistant', 'model': MODEL}
    return [dict(message, content=[{'type': 'text', 'text': ''.join(parts['pieces'])}]),
            dict(message, content=[{'type': 'tool_use', 'id': parts['call'], 'name': 'Bash',
                                    'input': {'command': 'make check'}}])]


def claude_reply(parts):
    """The assistant message of a turn's PARTS, whole, as the stream prints it."""
    text, call = claude_blocks(parts)
    return dict(text, content=text['content'] + call['content'])


# The lines Claude Code keeps that a reader does not show, by their
# bytes in a real log, where shown lines were 5.7% of its bytes: once a
# session, the skills' list; once a prompt, the tools' and agents' changes
# and a snapshot; once a model call, the request in three records, out of
# the chain.  A turn's hidden lines are SHOWN_TO_HIDDEN times its shown
# bytes, split in these proportions.
SKILL_LISTING = 61_718
PROMPT_HIDDEN = (('deferred_tools_delta', 17_940), ('prompt_snapshot', 80_806))
CALL_HIDDEN = (('api-request', 5_028), ('api-request-shape', 48_212), ('api-request-blob', 43_045))
SHOWN_TO_HIDDEN = (1 - .057) / .057


def hidden_sizes(kinds, shown):
    """KINDS' sizes for a turn that shows SHOWN bytes."""
    whole = sum(size for _, size in PROMPT_HIDDEN + CALL_HIDDEN)
    return [(kind, round(shown * SHOWN_TO_HIDDEN * size / whole)) for kind, size in kinds]


def filler(size):
    """SIZE characters of text, drawing nothing."""
    text = ' '.join(WORDS) + ' '
    return (text * (size // len(text) + 1))[:size]


def claude_attachment(base, kind, size, uuid, parent, clock):
    return dumps(dict(base, type='attachment', uuid=uuid, parentUuid=parent, timestamp=stamp(clock),
                      attachment={'type': kind, 'content': filler(size)}))


def claude_head(sid, cwd, clock):
    """A Claude session's first line: the skills' list, the chain's root."""
    return [claude_attachment(claude_base(sid, cwd), 'skill_listing', SKILL_LISTING, f'{sid}-k', None, clock)]


def claude_base(sid, cwd):
    return {'cwd': cwd, 'sessionId': sid, 'isSidechain': False, 'userType': 'external', 'version': '2.1.0'}


# A compaction every this many turns: about a context window's worth.
COMPACT_EVERY = 80


def claude_compaction(n, sid, base, clock):
    """The compaction before turn N: its boundary, a root that names the
    leaf before it (`logicalParentUuid'), and the summary after it."""
    boundary = f'{sid}-c{n}'
    return [dumps(dict(base, type='system', subtype='compact_boundary', uuid=boundary, parentUuid=None,
                       logicalParentUuid=f'{sid}-r{n - 1}', timestamp=stamp(clock), content='Conversation compacted',
                       compactMetadata={'trigger': 'auto', 'preTokens': 160000})),
            dumps(dict(base, type='user', uuid=f'{sid}-s{n}', parentUuid=boundary, isCompactSummary=True,
                       timestamp=stamp(clock), message={'role': 'user', 'content': 'Summary of the conversation so far.'}))]


def claude_shown(parts, n, sid, base, parent, clock):
    """Turn N's shown lines, from its PARTS: the prompt, under PARENT, then
    the reply a line a block, and the tool's result under its call."""
    prompt, text, call = f'{sid}-u{n}', f'{sid}-a{n}', f'{sid}-t{n}'
    said, called = claude_blocks(parts)
    result = {'role': 'user', 'content': [{'type': 'tool_result', 'tool_use_id': parts['call'],
                                           'content': parts['output']}]}
    return [dumps(dict(base, type='user', uuid=prompt, parentUuid=parent, timestamp=stamp(clock),
                       message={'role': 'user', 'content': parts['prompt']})),
            dumps(dict(base, type='assistant', uuid=text, parentUuid=prompt, timestamp=stamp(clock + 20),
                       message=said)),
            dumps(dict(base, type='assistant', uuid=call, parentUuid=text, timestamp=stamp(clock + 20),
                       message=called)),
            dumps(dict(base, type='user', uuid=f'{sid}-r{n}', parentUuid=call, sourceToolAssistantUUID=call,
                       timestamp=stamp(clock + 30), message=result))]


def claude_turn(rng, n, sid, cwd, clock, mark=None):
    """Turn N of Claude Code session SID, as its project transcript keeps
    it: the prompt's hidden attachments, its shown lines (`claude_shown')
    with the model call's request records (`CALL_HIDDEN') after the
    prompt.  Each line in the chain names the one before it
    (`parentUuid'), the first turn's names `claude_head''s; every
    COMPACT_EVERY turns a compaction comes first (`claude_compaction')."""
    parts = claude_parts(rng, n, mark)
    base = claude_base(sid, cwd)
    compacted = n > 0 and n % COMPACT_EVERY == 0
    head = claude_compaction(n, sid, base, clock) if compacted else []
    parent = f'{sid}-s{n}' if compacted else f'{sid}-r{n - 1}' if n else f'{sid}-k'
    attached = [f'{sid}-h{n}.{i}' for i in range(len(PROMPT_HIDDEN))]
    prompt, *reply = claude_shown(parts, n, sid, base, attached[-1], clock)
    shown = len(prompt) + sum(map(len, reply))
    for uuid, (kind, size) in zip(attached, hidden_sizes(PROMPT_HIDDEN, shown)):
        head.append(claude_attachment(base, kind, size, uuid, parent, clock))
        parent = uuid
    calls = [dumps(dict(base, type=kind, timestamp=stamp(clock + 1), content=filler(size)))
             for kind, size in hidden_sizes(CALL_HIDDEN, shown)]
    return head + [prompt] + calls + reply


def claude_stream(rng, n, sid, cwd, mark=None):
    """Turn N of Claude Code session SID as `claude -p --output-format
    stream-json' prints it, from the same draws as `claude_turn': (the
    prompt, its lines, no answer), the first turn's led by the session's
    init."""
    parts = claude_parts(rng, n, mark)
    event = lambda e: dumps({'type': 'stream_event', 'parent_tool_use_id': None, 'session_id': sid, 'event': e})
    lines = [dumps({'type': 'system', 'subtype': 'init', 'session_id': sid, 'cwd': cwd, 'model': MODEL,
                    'tools': ['Bash'], 'permissionMode': 'default'})] if n == 0 else []
    lines.append(event({'type': 'message_start', 'message': {'id': parts['message']}}))
    lines += [event({'type': 'content_block_delta', 'delta': {'type': 'text_delta', 'text': piece}})
              for piece in parts['pieces']]
    lines.append(dumps({'type': 'assistant', 'parent_tool_use_id': None, 'session_id': sid, 'message': claude_reply(parts)}))
    lines.append(dumps({'type': 'user', 'parent_tool_use_id': None, 'session_id': sid,
                        'message': {'role': 'user', 'content': [{'type': 'tool_result', 'tool_use_id': parts['call'],
                                                                 'content': parts['output']}]}}))
    lines.append(dumps({'type': 'result', 'subtype': 'success', 'session_id': sid, 'is_error': False,
                        'result': ''.join(parts['pieces']), 'total_cost_usd': 0.01, 'num_turns': n + 1}))
    return parts['prompt'], lines, None


def codex_parts(rng, n, mark=None):
    """Turn N's parts, drawn from RNG: the prompt, the reply in the pieces
    it streamed in, the command's id and its output.  With MARK, the reply
    is MARK alone, the output short (the drawing is the same)."""
    parts = {'prompt': words(rng, 8, 60), 'call': f'call_{n:06d}', 'message': f'msg_{n:06d}', 'turn': f'turn_{n:06d}',
             'pieces': [words(rng, 2, 9) + ' ' for _ in range(max(1, int(rng.lognormvariate(4.8, .8))))],
             'output': output(rng)}
    return dict(parts, pieces=[mark], output='ok') if mark else parts


def codex_turn(rng, n, sid, cwd, clock, mark=None):
    """Turn N of Codex thread SID, as its rollout keeps it: its lines."""
    def line(seconds, kind, payload):
        return dumps({'timestamp': stamp(seconds), 'type': kind, 'payload': payload})
    parts = codex_parts(rng, n, mark)
    prompt, call = parts['prompt'], parts['call']
    return [line(clock, 'turn_context', {'cwd': cwd, 'model': 'gpt-5.5', 'approval_policy': 'on-request'}),
            line(clock, 'event_msg', {'type': 'user_message', 'message': prompt}),
            line(clock, 'response_item', {'type': 'message', 'role': 'user',
                                          'content': [{'type': 'input_text', 'text': prompt}]}),
            line(clock + 20, 'response_item', {'type': 'message', 'role': 'assistant',
                                               'content': [{'type': 'output_text', 'text': ''.join(parts['pieces'])}]}),
            line(clock + 21, 'response_item', {'type': 'function_call', 'name': 'exec_command', 'call_id': call,
                                               'arguments': dumps({'cmd': 'make check'})}),
            line(clock + 30, 'response_item', {'type': 'function_call_output', 'call_id': call,
                                               'output': dumps({'output': parts['output']})}),
            line(clock + 31, 'event_msg', {'type': 'token_count',
                                           'info': {'last_token_usage': {'input_tokens': 1000 + 50 * n},
                                                    'model_context_window': 272000}}),
            line(clock + 31, 'event_msg', {'type': 'task_complete'})]


def codex_stream(rng, n, sid, cwd, mark=None):
    """Turn N of Codex thread SID as `codex app-server' sends it, from the
    same draws as `codex_turn': (the prompt, its notifications), with the
    answer its `turn/start' gets."""
    parts = codex_parts(rng, n, mark)
    turn, message, call = parts['turn'], parts['message'], parts['call']
    note = lambda method, params: dumps({'method': method, 'params': dict(params, threadId=sid)})
    item = lambda method, value: note(method, {'turnId': turn, 'item': value})
    user = {'type': 'userMessage', 'id': f'user_{n:06d}', 'content': [{'type': 'text', 'text': parts['prompt']}]}
    command = {'type': 'commandExecution', 'id': call, 'command': 'make check', 'cwd': cwd, 'status': 'inProgress'}
    lines = [note('turn/started', {'turn': {'id': turn, 'items': [], 'status': 'inProgress'}}),
             item('item/started', user), item('item/completed', user),
             item('item/started', {'type': 'agentMessage', 'id': message, 'text': ''})]
    lines += [note('item/agentMessage/delta', {'turnId': turn, 'itemId': message, 'delta': piece})
              for piece in parts['pieces']]
    lines += [item('item/completed', {'type': 'agentMessage', 'id': message, 'text': ''.join(parts['pieces'])}),
              item('item/started', command),
              item('item/completed', dict(command, status='completed', aggregatedOutput=parts['output'], exitCode=0)),
              note('thread/tokenUsage/updated', {'turnId': turn, 'tokenUsage': {
                  'last': {'totalTokens': 1000 + 50 * n}, 'total': {'totalTokens': 1000 * (n + 1)},
                  'modelContextWindow': 272000}}),
              note('turn/completed', {'turn': {'id': turn, 'items': [], 'status': 'completed', 'durationMs': 30000}})]
    return parts['prompt'], lines, {'turn': {'id': turn, 'items': [], 'status': 'inProgress'}}


def codex_head(sid, cwd, clock):
    return [dumps({'timestamp': stamp(clock), 'type': 'session_meta',
                   'payload': {'id': sid, 'cwd': cwd, 'timestamp': stamp(clock), 'originator': 'codex_cli_rs',
                               'cli_version': '0.164.0', 'instructions': None}})]


def codex_answers(sid, cwd):
    """What `codex app-server' answers Romacs's startup with, by method:
    {result, then} (the notifications after the answer)."""
    thread = {'id': sid, 'preview': '', 'cwd': cwd}
    return {'initialize': {'result': {'userAgent': 'codex_cli_rs/0.164.0'}},
            'thread/start': {'result': {'thread': thread, 'model': 'gpt-5.5', 'reasoningEffort': 'medium',
                                        'approvalPolicy': 'on-request', 'sandbox': {'type': 'workspaceWrite'},
                                        'cwd': cwd},
                             'then': [dumps({'method': 'thread/started', 'params': {'thread': thread}})]}}


# Each harness: where its log goes, the log's head, a turn of it, the turn
# as the harness prints it, and its answers to Romacs's startup.
HARNESSES = {
    'claude': (lambda config, sid, cwd, clock: config / 'projects' / cwd.replace('/', '-') / f'{sid}.jsonl',
               claude_head, claude_turn, claude_stream, lambda sid, cwd: None),
    'codex': (lambda config, sid, cwd, clock: config / 'sessions' / stamp(clock)[:10].replace('-', '/')
              / f'rollout-{stamp(clock)[:19].replace(":", "-")}-{sid}.jsonl',
              codex_head, codex_turn, codex_stream, codex_answers),
}


def session(harness, config, sid, cwd, megabytes, seed, clock, stream=None, mark=None):
    """One HARNESS session SID in CWD, of about MEGABYTES, under its config
    directory CONFIG, begun at CLOCK (seconds past EPOCH): its path and
    turns.  With STREAM, a path, the session as the harness printed it goes
    there too (replay_harness.py's input): a first line {"answers"} when
    the harness answers a startup (`codex_answers'), then one line a turn,
    {"prompt", "lines", "answer"} (`claude_stream', `codex_stream').  With
    MARK, a last turn replies MARK alone, so a reader can tell when the
    last turn is drawn."""
    where, head, turn, printed, answers = HARNESSES[harness]
    path = where(config, sid, cwd, clock)
    path.parent.mkdir(parents=True, exist_ok=True)
    rng, written, n = random.Random(seed), 0, 0
    target = megabytes * 1_000_000
    with open(path, 'w') as log:
        for line in head(sid, cwd, clock):
            log.write(line + '\n')
        slack = min(200_000, target / 10)
        while written < target - slack:
            text = '\n'.join(turn(rng, n, sid, cwd, clock + 60 * n)) + '\n'
            # A turn that would run past the size by more than the slack is
            # left out, unless it is the first.
            if n and written + len(text) > target + slack:
                break
            log.write(text)
            written += len(text)
            n += 1
        if mark:
            # The draws of the turn left out are not the mark's: drawn anew.
            rng = random.Random(seed)
            for i in range(n):
                turn(rng, i, sid, cwd, clock + 60 * i)
            log.write('\n'.join(turn(rng, n, sid, cwd, clock + 60 * n, mark)) + '\n')
            n += 1
    if stream:
        rng = random.Random(seed)
        with open(stream, 'w') as out:
            if (startup := answers(sid, cwd)):
                out.write(dumps({'answers': startup}) + '\n')
            for i in range(n):
                prompt, lines, answer = printed(rng, i, sid, cwd, mark if mark and i == n - 1 else None)
                out.write(dumps({'prompt': prompt, 'lines': lines, 'answer': answer}) + '\n')
    return path, n


def live_stream(path, sid, cwd, steps, seed=0):
    """A Claude session as it streams one long turn, written to PATH (a
    stream file, `session'): one prompt, answered by STEPS steps of text
    and a tool's call and result, as Claude Code loops through its tools,
    and one result at the end."""
    rng, prompts, lines = random.Random(seed), [], []
    for n in range(steps):
        prompt, turn, _ = claude_stream(rng, n, sid, cwd)
        prompts.append(prompt)
        lines += [line for line in turn if json.loads(line)['type'] != 'result']
    lines.append(dumps({'type': 'result', 'subtype': 'success', 'session_id': sid, 'is_error': False,
                        'result': 'done', 'total_cost_usd': 0.01, 'num_turns': steps}))
    Path(path).write_text(dumps({'prompt': prompts[0], 'lines': lines, 'answer': None}) + '\n')
    return len(lines)


def session_id(i):
    return f'{i:08x}-5c0e-4000-8000-{i:012x}'


def harnesses(n, mix):
    """N sessions' harnesses, spread through them in MIX's proportions
    ({harness: weight}): each the one furthest behind its share."""
    total, counts, order = sum(mix.values()), dict.fromkeys(mix, 0), []
    for i in range(n):
        harness = max(mix, key=lambda h: mix[h] * (i + 1) / total - counts[h])
        counts[harness] += 1
        order.append(harness)
    return order


def generate(home, sizes, mix, streams=None, mark=None):
    """Sessions of SIZES (megabytes) under HOME's harness config
    directories (~/.claude, ~/.codex), their harnesses in MIX's proportions
    (`harnesses'), each in one of a few project directories: a list of
    {harness, id, path, cwd, turns, stream}.  With STREAMS, a directory,
    each session's stream file goes there (`session')."""
    configs = {'claude': home / '.claude', 'codex': home / '.codex'}
    made = []
    for i, (megabytes, harness) in enumerate(zip(sizes, harnesses(len(sizes), mix))):
        sid = session_id(i)
        cwd = str(home / 'src' / f'project-{i % 12}')
        stream = streams / f'{sid}.jsonl' if streams else None
        if stream:
            stream.parent.mkdir(parents=True, exist_ok=True)
        path, turns = session(harness, configs[harness], sid, cwd, megabytes, seed=i, clock=600 * i, stream=stream,
                              mark=mark)
        made.append({'harness': harness, 'id': sid, 'path': str(path), 'cwd': cwd, 'turns': turns,
                     'stream': str(stream) if stream else None})
    return made
