"""A `claude -p --output-format stream-json' session's figures: pure."""
from collections import Counter
import json
import re

# The structured answer's tool, which `--json-schema' adds to every arm.
ANSWER_TOOL = 'StructuredOutput'
# Tools that run raw JavaScript or protocol calls: the escape hatch from
# a browser tool's own vocabulary.
ESCAPE = re.compile(r'eval|run_code|cdp|script')


def escapes(names):
    return sorted(n for n in names if ESCAPE.search(n))


def short(name):
    return name.split('__', 2)[-1] if name.startswith('mcp__') else name


def parse(lines):
    """What the session's stream says: its offered tools, its calls by
    tool, its answer and its final result's usage."""
    calls, offered, model, final, answer = Counter(), None, None, {}, None
    for line in lines:
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if event.get('type') == 'system' and event.get('subtype') == 'init':
            offered, model = event.get('tools'), event.get('model')
        message = event.get('message') if isinstance(event.get('message'), dict) else {}
        content = message.get('content') if isinstance(message.get('content'), list) else []
        for block in content:
            if block.get('type') == 'tool_use':
                if block.get('name') == ANSWER_TOOL:
                    answer = block.get('input')
                else:
                    calls[short(block.get('name', '?'))] += 1
        if event.get('type') == 'result':
            final = event
    if isinstance(final.get('structured_output'), (dict, list)):
        answer = final['structured_output']
    if answer is None:
        answer = last_json(final.get('result') or '')
    usage = final.get('usage') or {}
    parts = {'input': usage.get('input_tokens'), 'cache_read': usage.get('cache_read_input_tokens'),
             'cache_creation': usage.get('cache_creation_input_tokens')}
    return {
        'offered': offered,
        'resolved_model': model,
        'model_usage': final.get('modelUsage'),
        'by_tool': dict(calls),
        'calls': sum(calls.values()),
        'escape_calls': sum(n for name, n in calls.items() if ESCAPE.search(name)),
        'turns': final.get('num_turns'),
        'in_tok': sum(v or 0 for v in parts.values()) if usage else None,
        'in_parts': parts if usage else None,
        'out_tok': usage.get('output_tokens') if usage else None,
        'cost': final.get('total_cost_usd'),
        'ended': bool(final),
        'is_error': final.get('is_error'),
        'result_text': (final.get('result') or '')[-500:],
        'answer': answer,
    }


def last_json(text):
    """The last top-level JSON object in TEXT, or None."""
    found, at, decoder = None, text.find('{'), json.JSONDecoder()
    while at != -1:
        try:
            value, end = decoder.raw_decode(text, at)
            found, at = value, text.find('{', end)
        except ValueError:
            at = text.find('{', at + 1)
    return found
