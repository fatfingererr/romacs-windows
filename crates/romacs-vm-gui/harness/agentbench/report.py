"""agentbench's tables from results.json: pure.

Figures are medians over a task's successful sessions, so a fast failure
never looks like a win; success is n/N beside them, N without the
sessions the harness failed (scoring.py).  A wall time measured above the
run's --max-load is left out of the wall medians.  The wins table sums
each arm's per-task medians over the tasks every arm solved at least once,
the one set on which the arms did the same work, and, for each figure,
over those of them where every arm has the figure (the count is shown
when fewer).
"""
from collections import defaultdict
import re
import statistics

METRICS = (('calls', 'tool calls', '{:.0f}'), ('escape_calls', 'escape calls', '{:.0f}'),
           ('turns', 'model turns', '{:.0f}'), ('wall', 'wall s', '{:.0f}'), ('in_tok', 'input tokens', None),
           ('out_tok', 'output tokens', None), ('cost', 'cost $', '{:.3f}'))
NAMES = {'romacs': 'Romacs', 'playwright': 'Playwright MCP', 'chrome-devtools': 'Chrome DevTools MCP'}
ARM_STATUSES = ('ok', 'wrong', 'no-answer', 'timeout', 'error')


def tokens(value):
    return f'{value / 1000:.1f}k' if value >= 1000 else f'{value:.0f}'


def show(metric, value):
    if value is None:
        return '-'
    form = dict((m, f) for m, _, f in METRICS)[metric]
    return tokens(value) if form is None else form.format(value)


def median(values):
    values = [v for v in values if v is not None]
    return statistics.median(values) if values else None


def figure(sessions, metric, max_load):
    good = [s for s in sessions if s['status'] == 'ok']
    if metric == 'wall':
        good = [s for s in good if s.get('load', 0) <= max_load]
    return median(s.get(metric) for s in good)


def cells(data):
    """{(model, task, arm): {'ok', 'n', metric: median...}}, the harness's
    failures left out."""
    grouped = defaultdict(list)
    for s in data['sessions']:
        if s['status'] in ARM_STATUSES:
            grouped[(s['model'], s['task'], s['arm'])].append(s)
    max_load = data['meta'].get('max_load', 8.0)
    return {key: {'ok': sum(s['status'] == 'ok' for s in group), 'n': len(group),
                  **{m: figure(group, m, max_load) for m, _, _ in METRICS}}
            for key, group in grouped.items()}


def order(data):
    arms = list(data['meta']['arms'])
    tasks = [t for t in data['meta']['tasks'] if any(s['task'] == t for s in data['sessions'])]
    models = [m for m in data['meta']['models'] if any(s['model'] == m for s in data['sessions'])]
    return models, tasks, arms


def suite(data, model, table=None):
    """({arm: {ok, n, metric: sum}}, common tasks, {metric: tasks summed})."""
    table = table or cells(data)
    _, tasks, arms = order(data)
    common = [t for t in tasks if all(table.get((model, t, a), {}).get('ok') for a in arms)]
    counted = {m: [t for t in common if all(table[(model, t, a)][m] is not None for a in arms)] for m, _, _ in METRICS}
    out = {}
    for arm in arms:
        mine = [table[(model, t, arm)] for t in tasks if (model, t, arm) in table]
        out[arm] = {'ok': sum(c['ok'] for c in mine), 'n': sum(c['n'] for c in mine),
                    **{m: sum(table[(model, t, arm)][m] for t in counted[m]) if counted[m] else None
                       for m, _, _ in METRICS}}
    return out, common, counted


def header(data):
    meta = data['meta']
    host = meta.get('host', {})
    lines = [f'agentbench {meta["commit"][:12]}, {meta.get("started", "")}: {meta.get("task_set")} set '
             f'{str(meta.get("tasks_sha256"))[:12]}{" (dirty)" if meta.get("tasks_dirty") else ""}, '
             f'{len(meta["tasks"])} tasks, {meta["runs"]} runs, timeout {meta.get("timeout")} s, max load '
             f'{meta.get("max_load")}; {", ".join(meta.get("resolved_models") or meta["models"])} at effort '
             f'{meta.get("effort")}; {meta.get("claude", "")}; {host.get("cpu", "?")}, {host.get("os", "?")}', '']
    for arm, info in meta['arms'].items():
        if arm == 'romacs':
            what = (f'binary {str(info.get("binary_commit"))[:12]}, Lisp {str(info.get("lisp_commit"))[:12]}'
                    f'{" (dirty)" if info.get("lisp_dirty") else ""}, CEF {info.get("cef")}')
        else:
            what = f'{info.get("package")} {info.get("version")}, {info.get("chromium")}'
        lines.append(f'* {NAMES.get(arm, arm)}: {what}; {info.get("tool_count")} tools, '
                     f'{info.get("schema_bytes")} bytes of tool schemas, viewport {info.get("viewport")}; '
                     f'escape hatches {", ".join(info.get("escape_tools", [])) or "none"}')
    romacs = meta['arms'].get('romacs')
    if romacs and romacs.get('binary_commit') != romacs.get('lisp_commit'):
        lines += ['', f'**Mismatch: the Romacs binary is {str(romacs.get("binary_commit"))[:12]}, its Lisp '
                      f'{str(romacs.get("lisp_commit"))[:12]}.**']
    if meta.get('aborted'):
        lines += ['', f'Stopped: {meta["aborted"]}']
    return lines


def row(values):
    return '| ' + ' | '.join(values) + ' |'


def wins(data):
    """The short table: per model, each arm's tools, solved sessions and
    sums over the tasks every arm solved, the best of each in bold."""
    models, _, arms = order(data)
    info = data['meta']['arms']
    lines = []
    for model in models:
        sums, common, counted = suite(data, model)
        lines += [f'{model}, {len(common)} tasks every arm solved:', '',
                  row(['', *(NAMES.get(a, a) for a in arms)]), row(['---'] * (len(arms) + 1)),
                  row(['tools offered', *(str(info[a].get('tool_count')) for a in arms)]),
                  row(['tool schema bytes (each turn)', *(str(info[a].get('schema_bytes')) for a in arms)]),
                  row(['solved', *(f'{sums[a]["ok"]}/{sums[a]["n"]}' for a in arms)])]
        for metric, label, _ in METRICS:
            values = {a: sums[a][metric] for a in arms}
            best = min((v for v in values.values() if v is not None), default=None)
            shown = label if len(counted[metric]) == len(common) else f'{label} ({len(counted[metric])} tasks)'
            lines.append(row([shown, *(('**' + show(metric, values[a]) + '**') if values[a] is not None
                                       and values[a] == best and len(arms) > 1 else show(metric, values[a])
                                       for a in arms)]))
        lines.append('')
    return '\n'.join(lines)


def cell_text(text):
    return re.sub(r'\s+', ' ', str(text)).replace('|', '/')[:200]


def full(data):
    """Every arm and task, then the Romacs arm's losses and every session
    that did not succeed."""
    models, tasks, arms = order(data)
    table = cells(data)
    lines = header(data) + ['', '## Wins', '', wins(data)]
    for model in models:
        lines += [f'## {model} by task', '',
                  row(['task', 'arm', 'solved', *(label for _, label, _ in METRICS)]),
                  row(['---'] * (len(METRICS) + 3))]
        for task in tasks:
            for arm in arms:
                c = table.get((model, task, arm))
                if c:
                    lines.append(row([task, NAMES.get(arm, arm), f'{c["ok"]}/{c["n"]}',
                                      *(show(m, c[m]) for m, _, _ in METRICS)]))
        lines += ['', *losses(model, tasks, arms, table), '']
    failed = [s for s in data['sessions'] if s['status'] != 'ok']
    if failed:
        lines += ['## Sessions that did not succeed', '', row(['run', 'model', 'task', 'arm', 'status', 'why']),
                  row(['---'] * 6)]
        lines += [row([str(s.get('run')), s['model'], s['task'], NAMES.get(s['arm'], s['arm']), s['status'],
                       cell_text(s['why'])]) for s in failed]
    return '\n'.join(lines) + '\n'


def losses(model, tasks, arms, table):
    """Where Romacs solved less, or did worse than the best other arm on a
    task both solved."""
    if 'romacs' not in arms or len(arms) < 2:
        return []
    found = []
    for task in tasks:
        mine = table.get((model, task, 'romacs'))
        others = {a: table.get((model, task, a)) for a in arms if a != 'romacs' and table.get((model, task, a))}
        if not mine or not others:
            continue
        if mine['ok'] < mine['n'] and any(o['ok'] / o['n'] > mine['ok'] / mine['n'] for o in others.values()):
            found.append(f'* {task}: solved {mine["ok"]}/{mine["n"]}, '
                         + ', '.join(f'{NAMES.get(a, a)} {o["ok"]}/{o["n"]}' for a, o in others.items()))
            continue
        worse = []
        for metric, label, _ in METRICS:
            theirs = {a: o[metric] for a, o in others.items() if o['ok'] and o[metric] is not None}
            if mine['ok'] and mine[metric] is not None and theirs and mine[metric] > min(theirs.values()):
                best = min(theirs, key=theirs.get)
                worse.append(f'{label} {show(metric, mine[metric])} vs {show(metric, theirs[best])} ({NAMES.get(best, best)})')
        if worse:
            found.append(f'* {task}: ' + '; '.join(worse))
    return ['Romacs losses:', '', *(found or ['* none'])]
