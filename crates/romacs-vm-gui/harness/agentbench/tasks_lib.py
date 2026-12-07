"""Tasks, their prompts and their grading: pure functions, no processes.

A task set is a directory holding tasks.json (a list of tasks, or an object
with a "tasks" list) and fixtures/.  Each task has:

  id, category, prompt, rationale
  start   a URL, or `fixture:NAME.html' (served by the fixture server)
  answer  the JSON schema of the answer object the agent ends with
  check   one check or a list of them, all of which must pass:
            {"kind": "exact", "field": F, "value": V}
            {"kind": "regex", "field": F, "pattern": P}
            {"kind": "range", "field": F, "min": A, "max": B}
            {"kind": "set",   "field": F, "value": [...]}   (unordered)
            {"kind": "log",   "path": "/log", "fields": {...}}
          F is a dotted path into the answer; `type' is read as `kind'.
          Strings compare stripped and case-folded.  A log check passes
          when one POST the fixture server logged during the session has
          every given field (a list value: the same values in any order).
"""
import json
from pathlib import Path
import re

FIXTURE = 'fixture:'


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
        for check in checks(task):
            kind_of(check)
    return tasks


def url(start, base):
    """START as a URL: a fixture's under BASE (http://127.0.0.1:PORT)."""
    return f'{base}/{start[len(FIXTURE):]}' if start.startswith(FIXTURE) else start


def prompt(task, base):
    """The user message of TASK's session: its prompt, fixture references
    in it resolved, and where to start."""
    text = re.sub(r'fixture:([\w./-]+)', lambda m: url(m[0], base), task['prompt'])
    return f'{text}\n\nStart at: {url(task["start"], base)}\n'


def checks(task):
    check = task['check']
    return check if isinstance(check, list) else [check]


KINDS = ('exact', 'regex', 'range', 'set', 'log')


def kind_of(check):
    kind = check.get('kind', check.get('type'))
    if kind in ('server_log', 'server log'):
        kind = 'log'
    if kind not in KINDS:
        raise ValueError(f'unknown check kind {kind!r}: {json.dumps(check)}')
    return kind


def field(answer, path):
    value = answer
    for part in str(path).split('.') if path not in (None, '') else []:
        if isinstance(value, dict) and part in value:
            value = value[part]
        elif isinstance(value, list) and part.isdigit() and int(part) < len(value):
            value = value[int(part)]
        else:
            raise KeyError(path)
    return value


def norm(value):
    return value.strip().casefold() if isinstance(value, str) else value


def same(got, want):
    if isinstance(want, list):
        return isinstance(got, list) and sorted(map(json.dumps, map(norm, got))) == sorted(map(json.dumps, map(norm, want)))
    if isinstance(want, (int, float)) and not isinstance(want, bool) and isinstance(got, str):
        try:
            return float(got) == want
        except ValueError:
            return False
    return norm(got) == norm(want)


def logged_same(got, want):
    """A logged field GOT (a value, or a list when posted more than once)
    against WANT: a list matches the same values in any order."""
    if isinstance(want, list):
        return same(got if isinstance(got, list) else [got], want)
    return same(got[0] if isinstance(got, list) and len(got) == 1 else got, want)


def check_one(check, answer, log):
    """(passed, why) of one CHECK on ANSWER and the session's server LOG."""
    kind = kind_of(check)
    if kind == 'log':
        want = check.get('fields', {})
        path = check.get('path')
        for entry in log:
            if path and entry.get('path') != path:
                continue
            got = entry.get('fields', {})
            if all(k in got and logged_same(got[k], v) for k, v in want.items()):
                return True, 'logged'
        return False, f'no logged POST{" to " + path if path else ""} with {json.dumps(want)} (got {len(log)})'
    if not isinstance(answer, (dict, list)):
        return False, 'no answer'
    try:
        got = field(answer, check.get('field'))
    except KeyError:
        return False, f'answer has no {check.get("field")}'
    if kind == 'exact':
        return same(got, check['value']), f'{got!r} vs {check["value"]!r}'
    if kind == 'set':
        return same(got if isinstance(got, list) else [got], check['value']), f'{got!r} vs {check["value"]!r}'
    if kind == 'regex':
        return bool(re.search(check['pattern'], str(got))), f'{got!r} vs /{check["pattern"]}/'
    try:
        number = float(got)
    except (TypeError, ValueError):
        return False, f'{got!r} is not a number'
    low, high = check.get('min', float('-inf')), check.get('max', float('inf'))
    return low <= number <= high, f'{number} vs [{low}, {high}]'


def grade(task, answer, log):
    """(passed, why) of all TASK's checks."""
    results = [check_one(c, answer, log) for c in checks(task)]
    failed = [why for ok, why in results if not ok]
    return not failed, '; '.join(failed) if failed else 'ok'
