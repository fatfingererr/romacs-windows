"""agentbench's tables from results.json: pure.

Figures are medians over a task's successful sessions, so a fast failure
never looks like a win; success is n/N beside them.  A wall time measured
above the run's --max-load is left out of the wall medians.  The wins
table sums each arm's per-task medians over the tasks every arm solved at
least once, the one set on which the arms did the same work.
"""
from collections import defaultdict
import statistics

METRICS = (('calls', 'tool calls', '{:.0f}'), ('turns', 'model turns', '{:.0f}'), ('wall', 'wall s', '{:.0f}'),
           ('in_tok', 'input tokens', None), ('out_tok', 'output tokens', None), ('cost', 'cost $', '{:.3f}'))
NAMES = {'romacs': 'Romacs', 'playwright': 'Playwright MCP', 'chrome-devtools': 'Chrome DevTools MCP'}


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
    """{(model, task, arm): {'ok', 'n', metric: median..., 'escape'}}."""
    grouped = defaultdict(list)
    for s in data['sessions']:
        grouped[(s['model'], s['task'], s['arm'])].append(s)
    max_load = data['meta'].get('max_load', 8.0)
    return {key: {'ok': sum(s['status'] == 'ok' for s in group), 'n': len(group),
                  'escape': sum(s.get('escape_calls') or 0 for s in group),
                  **{m: figure(group, m, max_load) for m, _, _ in METRICS}}
            for key, group in grouped.items()}


def order(data):
    arms = list(data['meta']['arms'])
    tasks = [t for t in data['meta']['tasks'] if any(s['task'] == t for s in data['sessions'])]
    models = [m for m in data['meta']['models'] if any(s['model'] == m for s in data['sessions'])]
    return models, tasks, arms


def suite(data, model, table=None):
    """Each arm's sums of per-task medians over the tasks every arm solved,
    its sessions solved and escape calls: ({arm: {...}}, common tasks)."""
    table = table or cells(data)
    _, tasks, arms = order(data)
    common = [t for t in tasks if all(table.get((model, t, a), {}).get('ok') for a in arms)]
    out = {}
    for arm in arms:
        mine = [table[(model, t, arm)] for t in tasks if (model, t, arm) in table]
        sums = {}
        for metric, _, _ in METRICS:
            values = [table[(model, t, arm)][metric] for t in common]
            sums[metric] = sum(values) if values and None not in values else None
        out[arm] = {'ok': sum(c['ok'] for c in mine), 'n': sum(c['n'] for c in mine),
                    'escape': sum(c['escape'] for c in mine), **sums}
    return out, common


def header(data):
    meta = data['meta']
    lines = [f'agentbench {meta["commit"][:12]}, {meta.get("started", "")}: {len(meta["tasks"])} tasks, '
             f'{meta["runs"]} runs, {meta.get("claude", "")}', '']
    for arm, info in meta['arms'].items():
        if arm == 'romacs':
            what = (f'binary {str(info.get("binary_commit"))[:12]}, Lisp {str(info.get("lisp_commit"))[:12]}'
                    f'{" (dirty)" if info.get("lisp_dirty") else ""}, CEF {info.get("cef")}')
        else:
            what = f'{info.get("package")} {info.get("version")}, {info.get("chromium")}'
        lines.append(f'* {NAMES.get(arm, arm)}: {what}; {len(info.get("tools", []))} tools, '
                     f'escape hatches {", ".join(info.get("escape_tools", [])) or "none"}')
    return lines


def row(values):
    return '| ' + ' | '.join(values) + ' |'


def wins(data):
    """The short table: per model, each arm's solved sessions and its sums
    over the tasks every arm solved, the best of each marked."""
    models, _, arms = order(data)
    lines = []
    for model in models:
        sums, common = suite(data, model)
        lines += [f'{model}, {len(common)} tasks every arm solved:', '',
                  row(['', *(NAMES.get(a, a) for a in arms)]), row(['---'] * (len(arms) + 1)),
                  row(['solved', *(f'{sums[a]["ok"]}/{sums[a]["n"]}' for a in arms)])]
        for metric, label, _ in METRICS:
            values = {a: sums[a][metric] for a in arms}
            best = min((v for v in values.values() if v is not None), default=None)
            lines.append(row([label, *(('**' + show(metric, values[a]) + '**') if values[a] is not None
                                       and values[a] == best and len(arms) > 1 else show(metric, values[a])
                                       for a in arms)]))
        lines.append('')
    return '\n'.join(lines)


def full(data):
    """Every arm and task, then the Romacs arm's losses and every failed
    session."""
    models, tasks, arms = order(data)
    table = cells(data)
    lines = header(data) + ['', '## Wins', '', wins(data)]
    for model in models:
        lines += [f'## {model} by task', '',
                  row(['task', 'arm', 'solved', *(label for _, label, _ in METRICS), 'escapes']),
                  row(['---'] * (len(METRICS) + 4))]
        for task in tasks:
            for arm in arms:
                c = table.get((model, task, arm))
                if c:
                    lines.append(row([task, NAMES.get(arm, arm), f'{c["ok"]}/{c["n"]}',
                                      *(show(m, c[m]) for m, _, _ in METRICS), str(c['escape'])]))
        lines += ['', *losses(model, tasks, arms, table), '']
    failed = [s for s in data['sessions'] if s['status'] != 'ok' or s.get('tools_problem')]
    if failed:
        lines += ['## Failed sessions', '', row(['run', 'model', 'task', 'arm', 'status', 'why']), row(['---'] * 6)]
        lines += [row([str(s.get('run')), s['model'], s['task'], NAMES.get(s['arm'], s['arm']), s['status'],
                       (s['why'] + (f'; tools: {s["tools_problem"]}' if s.get('tools_problem') else ''))
                       .replace('|', '/')[:200]]) for s in failed]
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
