#!/usr/bin/env python3
"""The scoreboard: what a workload costs the main thread, Romacs against
pinned GNU where GNU can run it.

Each row composes a harness that already measures it, and adds what the
evaluator's own meters say.  The primary figures are main-thread work:

  instructions   the evaluator thread's retired user instructions;
  blocked        its blocking host calls (host.rs's `host::blocking', the
                 calls named HOST(block) and the process waits): how many, and
                 the milliseconds they took;
  major faults   pages it waited for the disk to bring in;

all read from the usage log's `main' records (romacs-usage-log.el;
romacs-vm-gui watchdog.rs), which a Romacs session writes at each flush.
Wall time comes second, each figure with the machine's load and memory
pressure beside it: under a 1-minute load above SMOKE_LOAD it is marked
SMOKE, a figure of a busy host, never a claim.

Rows:
  startup      perfbench's `launch to first paint' and `launch to idle'
               (bar 1 s to usable); its `main' record is the whole launch.
  restart      a supervised restart (restart_score.py) of a private server
               session, its agents' store empty, at a heavy user's sizes, and
               at those with three sessions streaming as it begins (the old
               exit's bar: under 1 s, its records' meters and stall stacks):
               up in (bar 30 s, over 60 s red), split into the old session's
               exit, start to the startup stall, the stall, its end to up,
               with the stall's meters and blocked time by host-call API, and
               what up waited for.  The agents' part is the heavy store's
               less the empty one's.  GNU has no supervised restart.
  open-large   perfbench's `open 15 MB header c-ts-mode' (bar 200 ms): each
               round's act between two flushes.
  agent-type   keypath's `chat-streams' fixture, three synthetic Claude
               sessions (fake_harness.py `slow', a line each 0.1 s) streaming
               beside the composer it types into, against `chat', the
               composer alone: key-to-glyph p99 (bar 8 ms), and the `main'
               records a second apart.  Romacs only: GNU has no agent chat.
  agent-stream slice 1's bar: agent_stream/'s synthetic Claude stream
               (cheap-elisp's rig).  Batch (agent_stream/run.py): evaluator
               instructions per record, Romacs with faces and without, GNU's
               unmodified agents module without (its reference line), at the
               committed journal and at four times its turns (gen.py), for
               the growth with chat size; the run's last line, which holds
               its lumps, kept beside the row.  GUI (keypath, the text
               fixture with --agent-stream): key-to-glyph p99 while the chat
               streams below at real pace, against the chat shown idle, and
               the keys that got no frame (refused of attempted).
  transcript   the largest transcript (a Claude session's harness log of
               --journal-mb, 381 by default, generated, its journal and store
               made through beta's supervisor and installer step:
               agent_fixture.py) opened in its chat, against a new chat of one
               turn: from the open to the last turn drawn, cold (no kept
               state) and kept.  Romacs only.  No harness opened a stored
               session's chat, so this one does, with parity_live's engine.

The agent fixtures need romacs-agent-host (--agent-host, by default beside
--romacs).  Their sizes (harness logs, journals, database) go to run.json.
Their sessions are Claude Code's alone for now (AGENTS_PENDING, beside
each agent row): Codex's replay is written (agent_fixture.py) and comes
in at his split later, agy's once its logs' format is known.

Results go to OUT/LABEL/: run.json (the binary, its commit, the machine
before and after each row, every command run), each row's harness output
beside it, and table.md.  Nothing is committed: OUT is a scratch directory.

usage: scoreboard.py --romacs BIN --commit SHA --profile NAME --out DIR [--label NAME]
                     [--rows ROW,...] [--runs N] [--gnu BIN] [--cache DIR]
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
TREE = HERE.parents[2]
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE / 'perfbench'))

import board_fixture  # noqa: E402
import parity_live  # noqa: E402
import restart_score  # noqa: E402
import transcript_fixture  # noqa: E402
sys.path.insert(0, str(HERE / 'keypath'))
import score as keypath_score  # noqa: E402

SMOKE_LOAD = 8
ROWS = ('startup', 'restart', 'open-large', 'agent-stream', 'agent-type', 'transcript', 'transcript-live', 'agent-board')


# --- the machine ----------------------------------------------------------------

def machine():
    """Load averages, memory and pressure now."""
    info = {line.split(':')[0]: int(line.split()[1]) for line in Path('/proc/meminfo').read_text().splitlines()}
    pressure = {}
    for kind in ('cpu', 'memory', 'io'):
        try:
            some = Path(f'/proc/pressure/{kind}').read_text().splitlines()[0].split()
            pressure[kind] = float(some[1].split('=')[1])
        except (OSError, IndexError, ValueError):
            pressure[kind] = None
    return {'t': time.time(), 'loadavg': Path('/proc/loadavg').read_text().split()[:3],
            'mem_total_mb': info['MemTotal'] // 1024, 'mem_available_mb': info['MemAvailable'] // 1024,
            'swap_used_mb': (info['SwapTotal'] - info['SwapFree']) // 1024,
            'pressure_some_avg10': pressure}


def smoke(*states):
    """Whether any of STATES had a 1-minute load above SMOKE_LOAD."""
    return any(float(s['loadavg'][0]) > SMOKE_LOAD for s in states if s)


# --- the usage log's records ------------------------------------------------------

def records(log):
    """LOG's JSON lines, in order."""
    if not Path(log).is_file():
        return []
    return [json.loads(line) for line in Path(log).read_text().splitlines() if line.startswith('{')]


def launches(log):
    """Per session in LOG (each opens with a `start' event), its last
    `main' record: a launch that exits at its first idle is all of it."""
    found, current = [], None
    for record in records(log):
        if record.get('kind') == 'session' and record.get('event') == 'start':
            if current is not None:
                found.append(current)
            current = {}
        elif record.get('kind') == 'main' and current is not None:
            current = record
    if current is not None:
        found.append(current)
    return found


def acts(log, note='perfbench'):
    """{act: [main record...]}: each `main' record written in the flush
    that put a NOTE note on the log, under the note's act."""
    found, pending = {}, None
    for record in records(log):
        if record.get('kind') == note:
            pending = record.get('act')
        elif record.get('kind') == 'main' and pending is not None:
            found.setdefault(pending, []).append(record)
            pending = None
    return found


def mains(log):
    """Every `main' record in LOG."""
    return [r for r in records(log) if r.get('kind') == 'main']


PRIMARY = (('instructions', 'main instructions', 1), ('blocked_calls', 'blocked calls', 1),
           ('blocked_ms', 'blocked ms', 1), ('major_faults', 'major faults', 1), ('cpu_ms', 'main CPU ms', 1))


def spread(values):
    """'median (min-max, n)' of VALUES, or None."""
    values = [v for v in values if v is not None]
    if not values:
        return None
    median = statistics.median(values)
    return {'median': median, 'min': min(values), 'max': max(values), 'n': len(values)}


def primary(rows, row, main_records, per=None, scale=1.0):
    """The primary figures of MAIN_RECORDS added to ROWS under ROW: each a
    spread over the records, divided by PER's field (a rate) when given;
    PER `ms', a record's span, with SCALE 1000 makes it a rate a second."""
    for field, metric, _ in PRIMARY:
        values = [(r.get(field) / r[per] * scale if per and r.get(per) else r.get(field)) if r.get(field) is not None else None
                  for r in main_records]
        rows.append({'row': row, 'metric': metric + (' per s' if per else ''),
                     'romacs': spread(values), 'gnu': None, 'bar': None,
                     'note': 'no counter' if all(v is None for v in values) else ''})


# --- the context ----------------------------------------------------------------------

class Run:
    def __init__(self, args):
        self.args = args
        self.dir = Path(args.out).expanduser().resolve() / args.label
        self.dir.mkdir(parents=True, exist_ok=False)
        # A launch that fails keeps its logs here, whoever deletes its tree
        # (parity_live.Engine.keep_failed): every harness run inherits it.
        os.environ['ROMACS_HARNESS_FAILED_LAUNCHES'] = str(self.dir / 'failed-launches')
        self.cache = Path(args.cache).expanduser().resolve()
        self.cache.mkdir(parents=True, exist_ok=True)
        self.meta = {'romacs': str(Path(args.romacs).resolve()), 'commit': args.commit, 'profile': args.profile, 'gnu': args.gnu,
                     'keypath_mesa': args.keypath_mesa,
                     'runs': args.runs, 'started': machine(), 'cpus': os.cpu_count(), 'commands': [], 'rows': {}}

    def command(self, row, argv, **kw):
        """Run ARGV for ROW, its output in ROW's directory; the command is recorded."""
        where = self.dir / row
        where.mkdir(exist_ok=True)
        self.meta['commands'].append({'row': row, 'argv': [str(a) for a in argv], 'env': kw.get('env_note')})
        with open(where / 'harness.log', 'ab') as log:
            done = subprocess.run([str(a) for a in argv], stdout=log, stderr=subprocess.STDOUT,
                                  timeout=kw.get('timeout', 7200), env=kw.get('env'))
        return done.returncode

    def save(self):
        (self.dir / 'run.json').write_text(json.dumps(self.meta, indent=1) + '\n')


def perfbench(run, row, only):
    """perfbench's ONLY rows, Romacs's usage log under ROW: (results, log)."""
    log = run.dir / row / 'usage.jsonl'
    out = run.cache / 'perfbench'
    before = set(out.glob('*/*/results.json'))
    code = run.command(row, [sys.executable, HERE / 'perfbench/perfbench.py', '--romacs', run.args.romacs,
                             '--gnu', run.args.gnu, '--runtime', TREE, '--commit', run.args.commit,
                             '--runs', run.args.runs, '--max-load', 1000, '--out', out, '--only', only,
                             '--romacs-env', f'ROMACS_USAGE_LOG={log}'])
    made = sorted(set(out.glob('*/*/results.json')) - before)
    if code or not made:
        raise RuntimeError(f'perfbench {only}: exit {code}, see {run.dir / row}/harness.log')
    shutil.copy(made[-1], run.dir / row / 'perfbench-results.json')
    return json.loads(made[-1].read_text()), log


def figure(results, name, engine, field):
    found = next((r for r in results['rows'] if r['row'] == name), None)
    value = found and found.get(engine) and found[engine].get(field)
    return value


# --- rows --------------------------------------------------------------------------------

def startup(run):
    results, log = perfbench(run, 'startup', 'launch to first paint,launch to idle')
    rows = []
    found = launches(log)
    if len(found) != run.args.runs + 1:
        raise RuntimeError(f'{len(found)} launches logged in {log}, not {run.args.runs + 1}')
    # The first launch warms the page cache; GNU's launches log nothing.
    primary(rows, 'startup (launch to idle)', found[1:])
    rows.append({'row': 'startup', 'metric': 'first frame s', 'romacs': figure(results, 'launch to first paint', 'romacs', 'wall'),
                 'gnu': None, 'bar': None, 'note': 'GNU has no paint mark'})
    for field, metric in (('wall', 'to usable (first idle) s'), ('instructions', 'all-thread instructions')):
        rows.append({'row': 'startup', 'metric': metric, 'romacs': figure(results, 'launch to idle', 'romacs', field),
                     'gnu': figure(results, 'launch to idle', 'gnu', field), 'bar': 1.0 if field == 'wall' else None,
                     'note': "perfbench: every thread but llvmpipe's" if field == 'instructions' else ''})
    return rows


def open_large(run):
    name = 'open 15 MB header c-ts-mode'
    results, log = perfbench(run, 'open-large', name)
    rows = []
    primary(rows, 'open-large', acts(log).get('open-header-ts', []))
    for field, metric, bar in (('wall', 'key to faces s', .2), ('block', 'longest block s', .2),
                               ('instructions', 'all-thread instructions', None)):
        rows.append({'row': 'open-large', 'metric': metric, 'romacs': figure(results, name, 'romacs', field),
                     'gnu': figure(results, name, 'gnu', field), 'bar': bar, 'note': ''})
    return rows


def keypath_args(run):
    """keypath/run.py's arguments for a timed Romacs composer session."""
    env = os.environ
    native = Path(run.args.keypath_native).expanduser()
    return ['--romacs', run.args.romacs, '--runtime', TREE, '--native', native,
            '--compositor', env.get('ROMACS_KEYPATH_LABWC') or native.parent / 'compositor/bin/labwc',
            '--randr', env.get('ROMACS_KEYPATH_RANDR') or Path(run.args.tools) / 'wlr-randr',
            *(['--mesa', run.args.keypath_mesa] if run.args.keypath_mesa else []),
            '--agent-bin-dir', Path(run.args.romacs).parent]


def agent_type(run):
    rows = []
    for fixture in ('chat', 'chat-streams'):
        out = run.dir / 'agent-type' / fixture
        code = run.command('agent-type', [sys.executable, HERE / 'keypath/run.py', 'timed', '--app', 'romacs',
                                          '--fixture', fixture, '--workloads', 'letters', '--usage-log', '--output', out,
                                          *keypath_args(run)], timeout=3600)
        report = next(iter(sorted(out.glob('*/report.json'))), None)
        data = json.loads(report.read_text()) if report else {}
        session = next((s for s in data.get('sessions', []) if s.get('fixture') == fixture), {})
        # As keypath's own table reads it (run.py `phase_report').
        keys = [k for phase in session.get('phases', {}).values() for k in phase if not k.get('reason')]
        summary = keypath_score.latency_summary(keys)
        note = f'exit {code}; {session.get("label", "")} {session.get("reason") or ""}'.strip()
        for metric, field in (('key-to-glyph p99 ms', 'p99_ms'), ('key-to-glyph p50 ms', 'p50_ms')):
            rows.append({'row': f'agent-type ({fixture})', 'metric': metric, 'romacs': summary[field], 'gnu': None,
                         'bar': 8.0 if field == 'p99_ms' else None,
                         'note': f'n={summary["n"]}; {note}; GNU has no agent chat'})
        logs = list(out.glob('**/usage.jsonl'))
        primary(rows, f'agent-type ({fixture})', [m for log in logs for m in mains(log)][2:], per='ms', scale=1000.0)
    return rows


def agent_stream(run):
    rig = HERE / 'agent_stream'
    rows, where = [], run.dir / 'agent-stream'
    where.mkdir(exist_ok=True)
    larger = run.cache / 'agent-stream' / 'claude-24.jsonl'
    if not larger.is_file():
        larger.parent.mkdir(parents=True, exist_ok=True)
        if run.command('agent-stream', [sys.executable, rig / 'gen.py', larger, '--turns', 24]):
            raise RuntimeError('gen.py failed')
    for journal, size in ((rig / 'claude.jsonl', 'x1'), (larger, 'x4')):
        for engine, noface in ((run.args.romacs, False), (run.args.romacs, True), ('gnu', True)):
            name = f"{'GNU' if engine == 'gnu' else 'Romacs'}{' noface' if noface else ''} {size}"
            out = where / f"batch-{name.replace(' ', '-')}.out"
            argv = [sys.executable, rig / 'run.py', engine, '--journal', journal, '--reps', run.args.runs,
                    '--gnu', run.args.gnu, '--work', run.cache / 'agent-stream' / 'work', *(['--noface'] if noface else [])]
            run.meta['commands'].append({'row': 'agent-stream', 'argv': [str(a) for a in argv]})
            done = subprocess.run([str(a) for a in argv], capture_output=True, text=True, timeout=7200,
                                  env={**os.environ, 'ROMACS_RUNTIME_ROOT': str(TREE)})
            out.write_text(done.stdout + done.stderr)
            figures = next((json.loads(line) for line in done.stdout.splitlines() if line.startswith('{')), {})
            value = spread(figures.get('runs', []))
            row = {'row': f'agent-stream ({size}{", no faces" if noface else ""})', 'metric': 'main instructions per record',
                   'romacs': None, 'gnu': None, 'bar': None,
                   'note': f"{SLICE1_BASELINE}; {figures.get('records')} records; "
                           f"{figures.get('counter', f'exit {done.returncode}')}; lumps: {out.name}"}
            row['gnu' if engine == 'gnu' else 'romacs'] = value
            rows.append(row)
    for pace in ('none', 'real'):
        out = where / f'keys-{pace}'
        code = run.command('agent-stream', [sys.executable, HERE / 'keypath/run.py', 'timed', '--app', 'romacs',
                                            '--fixture', 'text', '--workloads', 'letters', '--usage-log',
                                            '--agent-stream', rig / 'claude.jsonl', '--agent-stream-pace', pace,
                                            '--output', out, *keypath_args(run)], timeout=3600)
        rows += keypath_rows(out, 'text', f"agent-stream keys ({'streaming' if pace == 'real' else 'control, chat idle'})",
                             f'exit {code}')
        primary(rows, f"agent-stream keys ({pace})", [m for log in out.glob('**/usage.jsonl') for m in mains(log)][2:],
                per='ms', scale=1000.0)
    return rows


def keypath_rows(out, fixture, label, note):
    """Key-to-glyph p99 and p50 of keypath's report in OUT, and the keys that
    got no frame, as keypath's own table reads them (run.py `phase_report')."""
    report = next(iter(sorted(out.glob('*/report.json'))), None)
    data = json.loads(report.read_text()) if report else {}
    session = next((s for s in data.get('sessions', []) if s.get('fixture') == fixture), {})
    keys = [k for phase in session.get('phases', {}).values() for k in phase]
    summary = keypath_score.latency_summary([k for k in keys if not k.get('reason')])
    note = f'{note}; {session.get("label", "")} {session.get("reason") or ""}'.strip()
    return [{'row': label, 'metric': 'key-to-glyph p99 ms', 'romacs': summary['p99_ms'], 'gnu': None, 'bar': 8.0,
             'note': f'n={summary["n"]}; {note}'},
            {'row': label, 'metric': 'key-to-glyph p50 ms', 'romacs': summary['p50_ms'], 'gnu': None, 'bar': None, 'note': ''},
            {'row': label, 'metric': 'keys with no frame', 'romacs': sum(1 for k in keys if k.get('reason')),
             'gnu': None, 'bar': 0, 'note': f'of {len(keys)} attempted'}]


def transcript(run):
    """The largest transcript's chat opened, against a new chat's."""
    staged = staged_install(run)
    cache = fixture_cache(run, 'transcript')
    fixtures = transcript_fixture.ensure(cache, run.args.journal_mb, agent_host(run), staged)
    run.meta['transcript_fixtures'] = {name: json.loads((home / '.done').read_text()) for name, home in fixtures.items()}
    rows = []
    for name, fixture in fixtures.items():
        for regime in ('cold', 'kept'):
            samples = [transcript_fixture.open_once(staged, fixture, regime, run.dir / 'transcript', run.args.tools, cache)
                       for _ in range(run.args.runs)]
            label = f'transcript ({name}, {regime})'
            primary(rows, label, [s['main'] for s in samples if s.get('main')])
            rows.append({'row': label, 'metric': 'harness log bytes read', 'romacs': spread([s.get('bytes') for s in samples]),
                         'gnu': None, 'bar': None, 'note': 'GNU has no agent chat'})
            rows.append({'row': label, 'metric': 'open to last turn drawn s', 'romacs': spread([s.get('seconds') for s in samples]),
                         'gnu': None, 'bar': None, 'note': '; '.join(sorted({s['note'] for s in samples if s.get('note')}))
                         or 'GNU has no agent chat'})
    return rows


def transcript_live(run):
    """A live ring-host chat opened on the largest transcript against a new
    chat: both open to last turn drawn and an attached turn streaming."""
    staged = staged_install(run)
    cache = fixture_cache(run, 'transcript')
    host = agent_host(run)
    fixtures = transcript_fixture.ensure(cache, run.args.journal_mb, host, staged)
    run.meta['transcript_live_fixtures'] = {name: json.loads((home / '.done').read_text()) for name, home in fixtures.items()}
    rows = []
    for name, fixture in fixtures.items():
        samples = [transcript_fixture.live_once(staged, fixture, host, run.dir / 'transcript-live', run.args.tools, cache)
                   for _ in range(run.args.runs)]
        opens = [s['open'] for s in samples]
        streams = [s['stream'] for s in samples]
        open_label = f'transcript-live ({name}, open)'
        primary(rows, open_label, [s['main'] for s in opens if s.get('main')])
        rows.append({'row': open_label, 'metric': 'harness log bytes read', 'romacs': spread([s.get('bytes') for s in opens]),
                     'gnu': None, 'bar': None, 'note': 'GNU has no agent chat'})
        rows.append({'row': open_label, 'metric': 'open to last turn drawn s', 'romacs': spread([s.get('seconds') for s in opens]),
                     'gnu': None, 'bar': None, 'note': '; '.join(sorted({s['note'] for s in opens if s.get('note')}))
                     or 'GNU has no agent chat'})
        stream_label = f'transcript-live ({name}, stream)'
        primary(rows, stream_label, [s['main'] for s in streams if s.get('main')])
        rows.append({'row': stream_label, 'metric': 'attached turn streaming s', 'romacs': spread([s.get('seconds') for s in streams]),
                     'gnu': None, 'bar': None, 'note': '; '.join(sorted({s['note'] for s in streams if s.get('note')}))
                     or f"{streams[0].get('records', 0)} stream records; GNU has no agent chat"})
    return rows


def agent_board(run):
    """The agent board's first paint on 250-session and 2,500-session fixtures,
    cold (POSIX_FADV_DONTNEED on fixture files) and warm (page cache primed)."""
    staged = staged_install(run)
    cache = fixture_cache(run, 'agent-board')
    fixtures = board_fixture.ensure(cache)
    run.meta['agent_board_fixtures'] = {name: json.loads((home / '.done').read_text()) for name, home in fixtures.items()}
    rows = []
    for name, fixture in fixtures.items():
        for regime in ('cold', 'warm'):
            samples = [board_fixture.open_once(staged, fixture, regime, run.dir / 'agent-board', run.args.tools, cache)
                       for _ in range(run.args.runs)]
            label = f'agent-board ({name}, {regime})'
            primary(rows, label, [s['main'] for s in samples if s.get('main')])
            rows.append({'row': label, 'metric': 'first paint s', 'romacs': spread([s.get('seconds') for s in samples]),
                         'gnu': None, 'bar': None,
                         'note': '; '.join(sorted({s['note'] for s in samples if s.get('note')}))
                         or f"rows={samples[0].get('rows')}, sqlite={samples[0].get('sqlite_calls')}, scanned={samples[0].get('scanned_files')}; GNU has no agent board"})
    return rows


def restart(run):
    """A supervised restart, the agents' store empty and heavy; the heavy
    store's part beside them."""
    staged = staged_install(run)
    cache = fixture_cache(run, 'restart')
    rows, medians = [], {}
    heavy = restart_score.ensure_store(cache, staged, run.args.tools, run.args.commit, agent_host(run))
    run.meta['restart_store'] = json.loads((heavy / '.done').read_text())
    live = f'heavy, {restart_score.LIVE_SESSIONS} live'
    for name, store, streaming in (('empty', None, False), ('heavy', heavy, False), (live, heavy, True)):
        samples = [restart_score.restart_once(staged, store, run.dir / 'restart', run.args.tools, cache, streaming)
                   for _ in range(run.args.runs)]
        (run.dir / 'restart' / f"{name.replace(', ', '-').replace(' ', '-')}.json").write_text(json.dumps(samples, indent=1, default=str) + '\n')
        label = f'restart ({name} store)'
        rows += restart_score.rows(samples, label, spread)
        medians[name] = {r['metric']: r['romacs']['median'] for r in rows
                         if r['row'] == label and isinstance(r['romacs'], dict)}
    # The agents' share of each part of the split: slice 1's bar.
    rows += share(medians, 'heavy', 'empty', 'agents\' part',
                  ('up in s', 'old exits s', 'start to stall s', 'startup stall s', 'stall end to up s',
                   'startup stall instructions', 'startup stall blocked ms'))
    # The live sessions' share of the old exit (its bar: under 1 s).
    rows += share(medians, live, 'heavy', 'live sessions\' part',
                  ('old exits s', 'old exit instructions', 'old exit CPU ms', 'old exit blocked ms'))
    return rows


def share(medians, more, less, part, metrics):
    """The restart rows of METRICS in MEDIANS' case MORE less its case LESS,
    named PART."""
    return [{'row': f'restart ({part})', 'metric': f'{metric} (median, {more} less {less})',
             'romacs': medians[more][metric] - medians[less][metric], 'gnu': None, 'bar': None,
             'note': 'GNU has no supervised restart'}
            for metric in metrics
            if isinstance(medians[more].get(metric), (int, float)) and isinstance(medians[less].get(metric), (int, float))]


def agent_host(run):
    """The agent supervisor the fixtures run their sessions under."""
    return Path(run.args.agent_host or Path(run.args.romacs).resolve().with_name('romacs-agent-host'))


def fixture_cache(run, row):
    """ROW's fixtures for this build: beta's paths made their stores, so
    they are made again for each build, and another build's go."""
    parent = run.cache / row
    parent.mkdir(parents=True, exist_ok=True)
    for other in parent.iterdir():
        if other.name != run.args.commit:
            shutil.rmtree(other)
    return parent / run.args.commit


def staged_install(run):
    """The installation perfbench stages for this binary, staged if not yet."""
    import perfbench as bench
    cache = run.cache / 'perfbench' / 'cache'
    cache.mkdir(parents=True, exist_ok=True)
    staged, _ = bench.stage_install(cache, Path(run.args.romacs).resolve(), TREE)
    return staged


RUNNERS = {'startup': startup, 'restart': restart, 'open-large': open_large, 'agent-stream': agent_stream, 'agent-type': agent_type,
           'transcript': transcript, 'transcript-live': transcript_live, 'agent-board': agent_board}


# --- the table ----------------------------------------------------------------------------

def shown(value):
    if value is None:
        return '—'
    if isinstance(value, dict):
        return f"{shown(value['median'])} ({shown(value['min'])}–{shown(value['max'])}, n={value['n']})"
    if isinstance(value, float):
        return f'{value:,.3f}' if value < 100 else f'{value:,.0f}'
    return f'{value:,}' if isinstance(value, int) else str(value)


# What the agent stream's per-record rows are to slice 1.
SLICE1_BASELINE = "slice 1's baseline: its bar is main's work per record about 0, measured last on (a)'s store"
# The rows that run agent sessions, and the harnesses they leave out.
AGENT_ROWS = ('restart', 'agent-type', 'agent-stream', 'transcript', 'transcript-live')
AGENTS_PENDING = 'Claude only; Codex and agy pending'


def table(run, rows):
    lines = [f"# Scoreboard {run.args.label}", '',
             f"Romacs {run.meta['romacs']} at {run.args.commit}, cargo profile {run.args.profile}; GNU {run.args.gnu}.",
             f"Machine at start: load {' '.join(run.meta['started']['loadavg'])}, "
             f"{run.meta['started']['mem_available_mb']} MB available of {run.meta['started']['mem_total_mb']}.", '',
             '| Row | Metric | Romacs | GNU | Bar | Load (1-min, before→after) | Note |', '|---|---|---:|---:|---:|---|---|']
    for r in rows:
        state = run.meta['rows'].get(r['row'].split(' (')[0], {})
        before, after = state.get('before'), state.get('after')
        load = f"{before['loadavg'][0]}→{after['loadavg'][0]}" if before and after else ''
        wall = r['metric'].endswith((' s', ' ms')) and 'per' not in r['metric'] and 'CPU' not in r['metric'] and 'blocked' not in r['metric']
        name = r['row'].split(' (')[0]
        note = '; '.join(filter(None, [r['note'], AGENTS_PENDING if name in AGENT_ROWS else '']))
        note += ' SMOKE' if wall and smoke(before, after) else ''
        lines.append(f"| {r['row']} | {r['metric']} | {shown(r['romacs'])} | {shown(r['gnu'])} | {shown(r['bar'])} | {load} | {note} |")
    failed = sorted((run.dir / 'failed-launches').glob('*')) if (run.dir / 'failed-launches').is_dir() else []
    if failed:
        lines += ['', f'{len(failed)} launches failed before they were up; their logs:']
        lines += [f'- {path}' for path in failed]
    return '\n'.join(lines) + '\n'


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--romacs', required=True)
    parser.add_argument('--commit', required=True, help='the commit the binary was built from')
    parser.add_argument('--profile', required=True, help="the cargo profile the binary was built with (`gate')")
    parser.add_argument('--gnu', default=os.environ.get('ROMACS_GNU_ORACLE'))
    parser.add_argument('--out', required=True)
    parser.add_argument('--label', default=time.strftime('%Y%m%dT%H%M%S'))
    parser.add_argument('--cache', default='~/.cache/romacs/sb', help='fixtures and staged installs, kept between runs')
    parser.add_argument('--rows', default=','.join(ROWS))
    parser.add_argument('--runs', type=int, default=3)
    parser.add_argument('--journal-mb', type=int, default=381)
    parser.add_argument('--agent-host', help='the supervisor the agent fixture runs its sessions under '
                        '(default: romacs-agent-host beside --romacs)')
    parser.add_argument('--keypath-native', default='~/.cache/romacs/keypath/native')
    parser.add_argument('--keypath-mesa', default=os.environ.get('ROMACS_KEYPATH_MESA'),
                        help="the Mesa keypath's compositor renders with (keypath/run.py --mesa)")
    parser.add_argument('--tools', default=parity_live.TOOLS)
    args = parser.parse_args(argv)
    if not args.gnu:
        raise SystemExit('needs --gnu or $ROMACS_GNU_ORACLE')
    run = Run(args)
    rows = []
    for name in [r.strip() for r in args.rows.split(',') if r.strip()]:
        state = run.meta['rows'][name] = {'before': machine()}
        print(f'{name}: load {state["before"]["loadavg"][0]}', flush=True)
        try:
            rows += RUNNERS[name](run)
        except (RuntimeError, OSError, subprocess.SubprocessError, ValueError, KeyError) as error:
            state['error'] = str(error)
            rows.append({'row': name, 'metric': 'not measured', 'romacs': None, 'gnu': None, 'bar': None, 'note': str(error)[:200]})
        state['after'] = machine()
        run.save()
    run.meta['rows_out'] = rows
    run.save()
    text = table(run, rows)
    (run.dir / 'table.md').write_text(text)
    print(text)
    return 0


if __name__ == '__main__':
    sys.exit(main())
