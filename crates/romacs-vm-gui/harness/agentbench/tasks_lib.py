"""Tasks, their prompts and their grading: pure functions, no processes.

A task set is a directory holding tasks.json (a list of tasks) and
fixtures/; tasks/README.md states the contract.  Each task has an id, a
category, a prompt, a rationale, and:

  start   a URL, or `fixture:NAME' (served by the fixture server)
  answer  the JSON schema of the answer object the agent ends with
  check   {"all": [assertion...]}: the task passes when the answer
          validates against `answer' and every assertion passes:
            exact  answer[field] == expected (strict; "case_insensitive")
            regex  answer[field] matches pattern (flags, e.g. "i")
            range  min <= answer[field] <= max
            set    answer[field] has expected's elements, in any order,
                   and its length
            log    the session's fixture-server events, those matching
                   `filter' (a partial object), against `assert':
                   sequence (exactly these, in order), contains (one
                   matches), none (none matches) or field_equals
                   ({index, field, expected}) or field_absent
                   ({index, field}: that event lacks the field)
"""
import json
from pathlib import Path
import re

FIXTURE = 'fixture:'
KINDS = ('exact', 'regex', 'range', 'set', 'log')


def load(directory):
    """The tasks of the set in DIRECTORY, in file order."""
    data = json.loads((Path(directory) / 'tasks.json').read_text())
    tasks = data['tasks'] if isinstance(data, dict) else data
    seen = set()
    for task in tasks:
        for key in ('id', 'prompt', 'start', 'answer', 'check'):
            if key not in task:
                raise ValueError(f'task {task.get("id", "?")}: no {key}')
        if task['id'] in seen:
            raise ValueError(f'task {task["id"]}: duplicate id')
        seen.add(task['id'])
        for assertion in task['check']['all']:
            if assertion.get('kind') not in KINDS:
                raise ValueError(f'task {task["id"]}: unknown check kind {assertion.get("kind")!r}')
    return tasks


def url(start, base):
    """START as a URL: a fixture's under BASE (http://127.0.0.1:PORT)."""
    return f'{base}/{start[len(FIXTURE):]}' if start.startswith(FIXTURE) else start


def prompt(task, base):
    """The user message of TASK's session: its prompt, fixture references
    in it resolved, and where to start."""
    text = re.sub(r'fixture:([\w./-]+)', lambda m: url(m[0], base), task['prompt'])
    return f'{text}\n\nStart at: {url(task["start"], base)}\n'


def equal(got, want, fold=False):
    """Strict JSON equality, all the way down: true is not 1."""
    if isinstance(got, bool) != isinstance(want, bool):
        return False
    if isinstance(want, dict):
        return isinstance(got, dict) and got.keys() == want.keys() and all(equal(got[k], want[k], fold) for k in want)
    if isinstance(want, list):
        return isinstance(got, list) and len(got) == len(want) and all(equal(g, w, fold) for g, w in zip(got, want))
    if fold and isinstance(got, str) and isinstance(want, str):
        return got.casefold() == want.casefold()
    return got == want


def partial(value, pattern):
    """Whether VALUE has PATTERN's keys, recursively, with equal values."""
    if isinstance(pattern, dict):
        return isinstance(value, dict) and all(k in value and partial(value[k], v) for k, v in pattern.items())
    return equal(value, pattern)


def dig(value, path):
    for part in str(path).split('.'):
        if isinstance(value, dict) and part in value:
            value = value[part]
        elif isinstance(value, list) and part.lstrip('-').isdigit() and -len(value) <= int(part) < len(value):
            value = value[int(part)]
        else:
            raise KeyError(path)
    return value


FLAGS = {'i': re.I, 'm': re.M, 's': re.S, 'x': re.X}


def log_assertion(assertion, events):
    chosen = [e for e in events if partial(e, assertion.get('filter', {}))]
    (how, want), = assertion['assert'].items()
    if how == 'sequence':
        ok = len(chosen) == len(want) and all(partial(e, w) for e, w in zip(chosen, want))
    elif how == 'contains':
        ok = any(partial(e, want) for e in chosen)
    elif how == 'none':
        ok = not any(partial(e, want) for e in chosen)
    elif how == 'field_equals':
        try:
            ok = equal(dig(chosen[want['index']], want['field']), want['expected'])
        except (IndexError, KeyError):
            ok = False
    elif how == 'field_absent':
        try:
            dig(chosen[want['index']], want['field'])
            ok = False
        except KeyError:
            ok = True
        except IndexError:
            ok = False
    else:
        raise ValueError(f'unknown log assert {how!r}')
    return ok, f'log {how} {json.dumps(want)[:120]} over {len(chosen)} of {len(events)} events'


def assertion_passes(assertion, answer, events):
    """(passed, why) of one ASSERTION on ANSWER and the session's EVENTS."""
    kind = assertion['kind']
    if kind == 'log':
        return log_assertion(assertion, events)
    try:
        got = dig(answer, assertion['field'])
    except KeyError:
        return False, f'no {assertion["field"]} in the answer'
    shown = f'{assertion["field"]}={json.dumps(got)[:80]}'
    if kind == 'exact':
        return equal(got, assertion['expected'], assertion.get('case_insensitive', False)), shown
    if kind == 'regex':
        flags = sum(FLAGS[f] for f in assertion.get('flags', ''))
        return isinstance(got, str) and bool(re.search(assertion['pattern'], got, flags)), shown
    if kind == 'range':
        number = isinstance(got, (int, float)) and not isinstance(got, bool)
        return number and assertion.get('min', got) <= got <= assertion.get('max', got), shown
    if kind != 'set':
        raise ValueError(f'unknown check kind {kind!r}')
    want = assertion['expected']
    keys = [json.dumps(x, sort_keys=True) for x in got] if isinstance(got, list) else None
    return keys is not None and len(got) == len(want) and set(keys) == {json.dumps(x, sort_keys=True) for x in want}, shown


TYPES = {'object': dict, 'array': list, 'string': str, 'boolean': bool, 'null': type(None)}


def schema_errors(value, schema, at='answer'):
    """Where VALUE breaks SCHEMA: type, properties, required,
    additionalProperties false, items and enum; the rest is not checked."""
    kinds = schema.get('type')
    kinds = [kinds] if isinstance(kinds, str) else kinds
    if kinds and not any(of_type(value, k) for k in kinds):
        return [f'{at} is not {"/".join(kinds)}']
    if 'enum' in schema and not any(equal(value, e) for e in schema['enum']):
        return [f'{at} is not one of {schema["enum"]}']
    errors = []
    if isinstance(value, dict):
        properties = schema.get('properties', {})
        errors += [f'{at} has no {k}' for k in schema.get('required', []) if k not in value]
        if schema.get('additionalProperties') is False:
            errors += [f'{at} has {k}, not in the schema' for k in value if k not in properties]
        for k, sub in properties.items():
            if k in value:
                errors += schema_errors(value[k], sub, f'{at}.{k}')
    if isinstance(value, list) and isinstance(schema.get('items'), dict):
        for i, item in enumerate(value):
            errors += schema_errors(item, schema['items'], f'{at}[{i}]')
    return errors


def of_type(value, kind):
    if kind == 'integer':
        return isinstance(value, int) and not isinstance(value, bool)
    if kind == 'number':
        return isinstance(value, (int, float)) and not isinstance(value, bool)
    return isinstance(value, TYPES.get(kind, object))


def grade(task, answer, events):
    """(passed, why) of TASK on ANSWER and the session's server EVENTS."""
    if answer is None:
        return False, 'no answer'
    problems = schema_errors(answer, task['answer'])
    for assertion in task['check']['all']:
        ok, why = assertion_passes(assertion, answer, events)
        if not ok:
            problems.append(why)
    return not problems, '; '.join(problems) if problems else 'ok'
