"""The scoreboard's supervised restart row: a private server session,
restarted by `romacs-restart' as a server is (its supervisor, `romacs
--restart-supervise', starts the successor and judges it up), with the
time split from the supervisor's record and the successor's own records.

The session is the staged build serving NAME in its own labwc, HOME, XDG
and TMPDIR (parity_live.py), with no user manager to reach, so its client
starts it detached.  Its agents are a fixture: none, or a heavy user's
(`ensure_store', agent_fixture.py: SESSIONS session directories, JOURNALS
of them with records, their harness logs' sizes a log-normal's quantiles
at MEDIAN_MB and P90_MB, the largest LARGEST_MB; their journals and SQLite
store made by beta's own supervisor and installer step), warmed by a first
start of this build.  Their harnesses are MIX's: Claude Code's alone for
now.  Codex's sessions come in at his logs' split by files, 78 to 22:
1,491 Claude Code project transcripts across his three Claude config
directories to 416 Codex rollouts.  Agy's wait for a known format of its
logs.

The split, in seconds: the old session's exit (the record's `old-gone'),
from the successor's start to its startup stall, the stall itself, from
the stall's end to up (`target-up'), and up in all (`verified', bar 30 s,
over 60 s red); what up waited for (the record's `target-waiting'
phases); and the startup stall's meters (watchdog.rs): instructions, CPU,
run-queue wait, blocked time by host-call API and class, major faults.

With LIVE, LIVE_SESSIONS Claude sessions are streaming in the old session
when the restart begins: started through beta's supervisor, their harness
replay_harness.py replaying one long turn (`harness_logs.live_stream') a
line each LIVE_PACE seconds.  The old exit is then held to EXIT_BAR, and
its own records (`exit_records': the usage log's last `main' record and
any stall from the flush before the restart to its end) say what it did:
instructions, blocked time by host-call API and class, and the stacks its
stall sampled.
"""
from contextlib import contextmanager
import json
import math
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time

import agent_fixture
import harness_logs
import parity_live
import restart_live
import transcript_fixture

SESSIONS, JOURNALS = 2452, 1494
MIX = {'claude': 1}
MEDIAN_MB, P90_MB, LARGEST_MB = .334, 2.9, 381
SERVER = 'sb'
UP_BAR, UP_RED = 30, 60
EXIT_BAR = 1
LIVE_SESSIONS, LIVE_PACE, LIVE_STEPS = 3, .05, 20
REPLAY = Path(__file__).resolve().parent / 'replay_harness.py'
# LIVE_SESSIONS sessions started, each sent a prompt, kept as
# `scoreboard--live'; and whether each has streamed a while.
LIVE_START = '''(progn (require 'romacs-agent) (defvar scoreboard--live nil)
  (setq romacs-agent-claude-program {program}
        scoreboard--live (cl-loop repeat {n} collect (romacs-agent-start {cwd} "go")))
  t)'''
LIVE_STREAMING = "(and scoreboard--live (cl-every (lambda (s) (> (or (romacs-agent-seq s) 0) 200)) scoreboard--live))"

# The session's start is over with the agents: their restore ended (its
# tail ran), with FILL the store's fill (its batch process) too, and with
# FLIP the installer's staged records made the sessions' own (at idle).
SETTLED = '''(and (featurep 'romacs-agent-fold) (eq romacs-agent--restored romacs-agent--sessions)
     (not romacs-agent--restoring) (null romacs-agent--restore-pending)
     (or (not {fill}) (not (fboundp 'romacs-agent-store-fill))
         (and (bound-and-true-p romacs-agent-store--filled)
              (not (process-live-p romacs-agent-store--filling))))
     ;; With FLIP, what the installer staged is the sessions' own.
     (or (not {flip}) (not (fboundp 'romacs-agent-events--db)) (null (romacs-agent-events--db))
         (null (sqlite-select (romacs-agent-events--db) "select 1 from staged limit 1"))))'''


def journal_sizes(n=JOURNALS, median=MEDIAN_MB, p90=P90_MB, largest=LARGEST_MB):
    """N journal sizes in MB: N-1 quantiles of the log-normal whose median is
    MEDIAN and 90th percentile P90, none above LARGEST, and LARGEST."""
    normal = statistics.NormalDist()
    sigma = math.log(p90 / median) / normal.inv_cdf(.9)
    sizes = [median * math.exp(sigma * normal.inv_cdf((i + .5) / (n - 1))) for i in range(n - 1)]
    return [min(size, largest) for size in sizes] + [largest]


def ensure_store(cache, staged, tools, commit, host):
    """The agent fixture at a heavy user's sizes (agent_fixture.py: harness
    logs, and the store beta's supervisor and installer made of them),
    made into CACHE once, and warmed once for build COMMIT: a session of
    STAGED has run its start on it (its restore, its fill, the staged
    records made the sessions' own), as a user's first start after the
    install does.  A directory of the warm `.claude' and `agents'."""
    warm = cache / f'agent-store-warm-{commit}'
    if (warm / '.done').is_file():
        return warm
    home = agent_fixture.ensure(cache, host, staged, lambda h: agent_fixture.env_for_home(staged, h),
                                journal_sizes(), SESSIONS, MIX)
    view = cache / 'agent-view'
    if view.exists():
        shutil.rmtree(view)
    view.mkdir()
    (view / '.claude').symlink_to(home / '.claude')
    (view / 'agents').symlink_to(home / '.local/state/romacs/agents')
    with serve(staged, view, tools, cache) as (engine, root, private, _):
        try:
            parity_live.wait(lambda: engine.ask(SETTLED.format(fill='t', flip='t')), 3600, 'the warming start', engine.process, 2)
            engine.ask("(progn (run-at-time 0.1 nil #'kill-emacs 0) t)")
            parity_live.wait(lambda: engine.process.poll() is not None, 120, 'the warming session\'s exit', None, .5)
        finally:
            engine.stop()
    if warm.exists():
        shutil.rmtree(warm)
    warm.mkdir()
    for name, where in (('.claude', private / '.claude'), ('agents', private / '.local/state/romacs/agents')):
        subprocess.run(['cp', '-a', '--reflink=auto', str(where), str(warm / name)], check=True, timeout=1800)
    shutil.copy(home / '.done', warm / '.done')
    shutil.rmtree(root, ignore_errors=True)
    return warm


@contextmanager
def serve(staged, store, tools, cache, live=False):
    """A private session of STAGED serving SERVER, its harness logs and
    agents' store copies of STORE's `.claude' and `agents' (None: none),
    its usage logged; with LIVE, the stream its live sessions replay
    written, and given them: (engine, root, home, log). The caller stops
    the session and any successor before leaving the context."""
    base = cache / 'w'
    base.mkdir(parents=True, exist_ok=True)
    root, home, env = parity_live.private_tree('romacs', base, tools, prefix='sb-restart-')
    log = root / 'usage.jsonl'
    if store:
        agents = home / '.local/state/romacs/agents'
        agents.parent.mkdir(parents=True, exist_ok=True)
        for source, target in ((store / '.claude', home / '.claude'), (store / 'agents', agents)):
            subprocess.run(['cp', '-a', '-H', '--reflink=auto', str(source), str(target)],
                           check=True, timeout=1800)
    env = transcript_fixture.staged_env(staged, env, log)
    if live:
        (home / '.claude').mkdir(exist_ok=True)
        stream = root / 'live.jsonl'
        harness_logs.live_stream(stream, 'live', str(home), LIVE_STEPS)
        env.update(REPLAY_HARNESS_STREAM=str(stream), REPLAY_HARNESS_PACE=str(LIVE_PACE))
    # Keep the server socket path short while the fixture stays on the reflink filesystem.
    with tempfile.TemporaryDirectory(prefix='sb-run-', dir='/tmp') as runtime:
        env['XDG_RUNTIME_DIR'] = runtime
        engine = parity_live.romacs_engine(str(staged), root, home, env, transcript_fixture.INIT, None, 120, tools,
                                           args=('--serve', SERVER, '--serve-frame', '--serve-landing'))
        yield engine, root, home, log


def first(record, phase):
    """The `at' of RECORD's first PHASE, or None."""
    return next((p['at'] for p in record.get('phases', []) if p['phase'] == phase), None)


def split(record, stall, pressed):
    """The restart's parts in seconds, from the supervisor's RECORD, the
    successor's startup STALL record (None: its startup was no stall) and
    when the restart was asked (PRESSED, epoch seconds)."""
    begun = record.get('begun')
    starting, up = first(record, 'target-starting'), first(record, 'target-up')
    parts = {'asked to supervisor': begun - pressed if begun else None,
             'old exits': first(record, 'old-gone'),
             'up in': first(record, 'verified'),
             'verdict': record.get('verdict'),
             'waited for': [p['detail'].get('reason') for p in record.get('phases', []) if p['phase'] == 'target-waiting']}
    if stall and begun and starting is not None:
        end = stall['t']
        parts.update({'start to stall': end - stall['ms'] / 1000 - (begun + starting),
                      'startup stall': stall['ms'] / 1000,
                      'stall end to up': begun + up - end if up is not None else None})
    return parts


def successor_records(log):
    """The usage log records LOG's last session wrote: the successor's."""
    records = [json.loads(line) for line in Path(log).read_text().splitlines() if line.startswith('{')] \
        if Path(log).is_file() else []
    starts = [i for i, r in enumerate(records) if r.get('kind') == 'session' and r.get('event') == 'start']
    return records[starts[-1]:] if len(starts) > 1 else []


def strays(root):
    """The pids of what a session under ROOT left running past it: restart
    supervisors whose plan is under ROOT, agents' supervisors whose session
    directory is."""
    found = []
    for entry in Path('/proc').iterdir():
        if entry.name.isdigit():
            try:
                args = (entry / 'cmdline').read_bytes().split(b'\0')
            except OSError:
                continue
            ours = any(a.startswith(bytes(root)) for a in args)
            if ours and (b'--restart-supervise' in args or Path(args[0].decode(errors='replace')).name == 'romacs-agent-host'):
                found.append(int(entry.name))
    return found


def exit_records(log, pressed):
    """The old session's own records of its exit in LOG: past the last
    `scoreboard' note (made with the flush before the restart, asked at
    PRESSED), its last `main' record and its longest stall made after
    PRESSED (the stall it ended in is `ongoing')."""
    records = [json.loads(line) for line in Path(log).read_text().splitlines() if line.startswith('{')] \
        if Path(log).is_file() else []
    marks = [i for i, r in enumerate(records) if r.get('kind') == 'scoreboard']
    if not marks:
        return {}
    span = records[marks[-1] + 1:]
    starts = [i for i, r in enumerate(span) if r.get('kind') == 'session' and r.get('event') == 'start']
    span = span[:starts[0]] if starts else span
    late = [r for r in span if r.get('t', pressed) >= pressed]
    stalls = [r for r in late if r.get('kind') == 'stall']
    return {'main': next((r for r in reversed(late) if r.get('kind') == 'main'), None),
            'stall': max(stalls, key=lambda r: r.get('ms', 0), default=None)}


def restart_once(staged, store, out, tools, cache, live=False, timeout=900):
    """One supervised restart of a private server session whose agents'
    store is STORE (None: empty), with LIVE sessions streaming as it
    begins: {split, stall, exit, sqlite_mb, ...}."""
    with serve(staged, store, tools, cache, live) as (engine, root, home, log):
        return restart_session(engine, root, home, log, out, store, live, timeout)


def restart_session(engine, root, home, log, out, store, live, timeout):
    agents = home / '.local/state/romacs/agents'
    result = {'root': root.name, 'store': 'heavy' if store else 'empty', 'live': LIVE_SESSIONS if live else 0}
    successor = None
    try:
        if store:
            parity_live.wait(lambda: engine.ask(SETTLED.format(fill='t', flip='nil')), timeout,
                             'the old session\'s agent restore and fill', engine.process, 1)
        result['sqlite_mb'] = round(sum(p.stat().st_size for p in agents.glob('sessions.sqlite*')) / 1e6, 1)
        if live:
            (home / 'src').mkdir(exist_ok=True)
            engine.ask(LIVE_START.format(program=parity_live.lisp_string(str(REPLAY)), n=LIVE_SESSIONS,
                                         cwd=parity_live.lisp_string(str(home / 'src'))), 120)
            parity_live.wait(lambda: engine.ask(LIVE_STREAMING), 120, 'the live sessions streaming', engine.process, .5)
        engine.ask('(progn (romacs-usage-log-note "scoreboard" :act "restart") (romacs-usage-log-flush) t)')
        (engine.probe_dir / 'alive').unlink()
        pressed = time.time()
        engine.ask("(progn (run-at-time 0.1 nil #'romacs-restart t) t)")
        restarts = home / '.local/state/romacs/restarts'
        record = parity_live.wait(lambda: next((json.loads(p.read_text()) for p in restarts.glob('*.json')
                                                if json.loads(p.read_text()).get('verdict')), None) if restarts.is_dir() else None,
                                  timeout, 'the supervisor\'s verdict', None, 1)
        if (engine.probe_dir / 'alive').exists():
            successor = restart_live.Pid(int((engine.probe_dir / 'pid').read_text()))
            engine.process = successor
            engine.ask('(progn (romacs-usage-log-flush) t)')
        records = successor_records(log)
        stall = next((r for r in records if r.get('kind') == 'stall' and r.get('during') == 'startup'), None)
        result.update(split=split(record, stall, pressed), stall=stall, record=record, exit=exit_records(log, pressed),
                      main=next((r for r in records if r.get('kind') == 'main'), None))
    finally:
        engine.stop()
        for process in [successor] + [restart_live.Pid(pid) for pid in strays(root)]:
            if process and process.poll() is None:
                process.terminate()
                try:
                    process.wait(15)
                except subprocess.TimeoutExpired:
                    process.kill()
        out.mkdir(parents=True, exist_ok=True)
        for name in ('usage.jsonl', 'engine.log'):
            if (root / name).is_file():
                shutil.copy(root / name, out / f'{root.name}-{name}')
        shutil.rmtree(root, ignore_errors=True)
    return result


def by_api(stall):
    """STALL's blocked time by API and class, the longest first, as text."""
    tallies = sorted((stall or {}).get('blocked_by', []), key=lambda t: -t[3])
    return '; '.join(f'{api}/{klass} {ms / 1000:.2f} s ({calls})' for api, klass, calls, ms in tallies[:6]) or None


def stacks(stall, frames=4):
    """What STALL's samples hold, as text: each distinct stack's innermost
    FRAMES functions with how many samples took it, the commonest first,
    then the blocking calls in progress as they were taken."""
    taken = {}
    for sample in (stall or {}).get('samples', []):
        key = ' < '.join(sample[:frames]) or '(no stack)'
        taken[key] = taken.get(key, 0) + 1
    text = '; '.join(f'{n}x {key}' for key, n in sorted(taken.items(), key=lambda kv: -kv[1]))
    calls = [f'{c[0]}/{c[1]} {c[2]} ms' for c in (stall or {}).get('host_calls', []) if c]
    # Builds before the span stamp on the call in progress (Sol's S1) could
    # name a call of the next span: those names are argued, not read.
    return ' | '.join(filter(None, [text, 'in calls [A]: ' + ', '.join(calls) if calls else ''])) or None


def exit_rows(samples, label, spread):
    """The old exit's own rows of SAMPLES (`exit_records'), under LABEL:
    from the flush before the restart to the old session's end."""
    exits = [s.get('exit') or {} for s in samples]
    mains = [e.get('main') or {} for e in exits]
    note = f"{samples[0].get('live', 0) if samples else 0} live sessions; flush before the restart to the old end"
    out = [{'row': label, 'metric': f'old exit {name}', 'romacs': spread([m.get(field) for m in mains]), 'gnu': None,
            'bar': None, 'note': note}
           for field, name in (('instructions', 'instructions'), ('cpu_ms', 'CPU ms'), ('blocked_ms', 'blocked ms'),
                               ('blocked_calls', 'blocked calls'), ('major_faults', 'major faults'))]
    middle = sorted(range(len(samples)), key=lambda i: samples[i].get('split', {}).get('old exits') or 0)
    pick = exits[middle[len(middle) // 2]] if middle else {}
    out.append({'row': label, 'metric': 'old exit blocked by API (median run)', 'romacs': by_api(pick.get('main')),
                'gnu': None, 'bar': None, 'note': ''})
    out.append({'row': label, 'metric': 'old exit stall samples (median run)', 'romacs': stacks(pick.get('stall')),
                'gnu': None, 'bar': None,
                'note': f"stall {pick['stall'].get('ms')} ms" if pick.get('stall') else 'no stall over the threshold'})
    return out


def unattributed(stall):
    """STALL's milliseconds no meter names, or None without its meters."""
    parts = [stall.get(k) for k in ('ms', 'cpu_ms', 'run_delay_ms', 'blocked_ms')]
    return None if None in parts else parts[0] - sum(parts[1:])


def rows(samples, label, spread):
    """The scoreboard rows of SAMPLES, one store's restarts, under LABEL."""
    out = []

    def add(metric, values, bar=None, note=''):
        out.append({'row': label, 'metric': metric, 'romacs': spread(values), 'gnu': None, 'bar': bar,
                    'note': note or 'GNU has no supervised restart'})

    parts = [s.get('split', {}) for s in samples]
    ups = [p.get('up in') for p in parts]
    red = sum(1 for u in ups if u is not None and u > UP_RED)
    add('up in s', ups, UP_BAR, f'{red} of {len(ups)} over {UP_RED} s (red)' if red else '')
    for part in ('asked to supervisor', 'old exits', 'start to stall', 'startup stall', 'stall end to up'):
        add(f'{part} s', [p.get(part) for p in parts], EXIT_BAR if part == 'old exits' else None)
    stalls = [s.get('stall') or {} for s in samples]
    for field, metric in (('instructions', 'startup stall instructions'), ('cpu_ms', 'startup stall CPU ms'),
                          ('run_delay_ms', 'startup stall run-queue wait ms'), ('blocked_ms', 'startup stall blocked ms'),
                          ('blocked_calls', 'startup stall blocked calls'), ('major_faults', 'startup stall major faults')):
        add(metric, [s.get(field) for s in stalls])
    # What no meter names: the stall's time less its CPU, its wait for a
    # processor and its blocking calls (an unwrapped wait: a stat, a write).
    add('startup stall unattributed wait ms', [unattributed(s) for s in stalls])
    mains = [s.get('main') or {} for s in samples]
    for field, metric in (('instructions', 'successor to the flush after up: instructions'),
                          ('blocked_ms', 'successor to the flush after up: blocked ms'),
                          ('major_faults', 'successor to the flush after up: major faults')):
        add(metric, [m.get(field) for m in mains])
    out += exit_rows(samples, label, spread)
    middle = sorted(samples, key=lambda s: s.get('split', {}).get('up in') or 0)[len(samples) // 2] if samples else {}
    out.append({'row': label, 'metric': 'blocked by API (median run)', 'romacs': by_api(middle.get('stall')), 'gnu': None,
                'bar': None, 'note': ''})
    waited = middle.get('split', {}).get('waited for', [])
    out.append({'row': label, 'metric': 'up waited for (median run)', 'romacs': ' → '.join(waited) or None, 'gnu': None,
                'bar': None, 'note': f"verdicts: {', '.join(sorted({p.get('verdict') or '?' for p in parts}))}; "
                                     f"sessions.sqlite {', '.join(str(s.get('sqlite_mb')) for s in samples)} MB"})
    return out
