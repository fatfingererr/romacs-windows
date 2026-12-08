#!/usr/bin/env python3
"""Scaling probes: each subsystem's work at size N and K*N, and its exponent.

Every probe of scaling/probes.el runs at N and at K*N (K is 4 unless the
probe says otherwise), each in a fresh session, and is measured by the
instructions the evaluating thread retires in its body (`romacs-instructions',
a pinned hardware counter: repeatable and load-insensitive, unlike time).
The empirical exponent is

    log(work(K*N) / work(N)) / log(K)

1 for linear work, about 1.15 for n log n at these sizes, 2 for quadratic.
A probe passes when its exponent is within its budget (default 1.25); a
probe whose super-linear cost is a known, ticketed debt (:known) reports
KNOWN instead of failing.  A probe that claims N costs it nothing gives a
:slope instead: the most instructions its work may grow by per unit of N
and step,

    (work(K*N) - work(N)) / ((K - 1) * N * steps),

which holds what it claims however large the fixed cost under it is (an
exponent over total work moves when that cost moves, either way); the
exponent is still reported.  A body that does under MIN_WORK instructions at
N is refused: its exponent would measure the probe's own overhead.  A
:stack probe also passes only if the native stack room it records at each
`scaling-stack-mark' varies by under STACK_SLACK bytes at K*N: a loader that
keeps a native frame per form fails it long before it exhausts the stack.

Batch probes run as `BINARY -Q --batch -l probes.el --eval (scaling-run ...)'
sessions restored from a batch world prepared once, three a size, each with
another number of conses kept live before the setup (HEAP_OFFSETS): the
work counted is their median, so a size's count does not depend on where
the heap happened to put the probe's objects.  The sessions share a store every job
shares (OUTPUT/worlds); each job's sessions run in a private
HOME of its own.  GUI probes (:gui) run as `BINARY -Q --loadup' windows,
restored from the GUI world prepared in their HOME's own store (a GUI world
is keyed on HOME, and a session prunes its store to a few), in a private
headless labwc per job, the jobs side by side: each session is measured by its own counter,
which sessions beside it do not move.  Once idle the session sets the probe up, then runs its R steps from
a chain of timers, each once the host has redisplayed the step before
(`romacs--redisplay-since-mark': a paint in flight holds the next one
back), and counts from before the first step to after the last step's
layout and paint submission; the steps' work includes the redisplay they
cause.  A GUI measurement is refused
unless the host's diagnostics show a paint submitted (laid out by the
evaluator) after every step, before the next step's mark or the end mark;
an :idle probe's steps change nothing shown, so a step a paint followed is
set aside: the host repaints for reasons of its own now and then, and that
paint is no part of an idle step's work.  Its work is that of the steps no
paint followed, scaled to all of them, and its measurement is refused when
more than a tenth of its steps were set aside.

--record profiles the body of every batch probe over its budget at K*N
with `perf record --call-graph fp', counting only while the probe enables
it, and writes each probe's top inclusive symbols beside the report (as
PROBE.callgraph.txt).  Whole stacks need frame pointers: measure a build
made with RUSTFLAGS='-C force-frame-pointers=yes'.

A batch session is bounded by --timeout seconds of CPU (RLIMIT_CPU), which
a loaded host does not use up the way it stretches wall time; the wall
clock, at ten times that, only ends a session that waits without working.

Writes OUTPUT/report.json (status PASS or FAIL) and OUTPUT/table.md, and
prints the table.

usage: scaling_live.py --binary PATH --output DIR [--only NAME ...]
                       [--mode all|batch|gui] [--jobs N] [--record]
                       [--timeout 300]
"""
import argparse
import concurrent.futures
import json
import math
import os
from pathlib import Path
import queue
import shutil
import signal
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
PROBES = HERE / 'scaling' / 'probes.el'
MIN_WORK = 1_000_000
STACK_SLACK = 64 * 1024
# Conses kept live before a batch probe's setup, one session each: a count
# is their median (`run_batch_probe').
HEAP_OFFSETS = (0, 1000, 5000)
DEFAULT_BUDGET = 1.25
# The share of an :idle GUI probe's steps a stray paint may set aside.
IDLE_ODD = 0.1
# A session that spends no CPU for this many times its CPU bound is hung.
WALL_FACTOR = 10


class Refused(Exception):
    """A session or measurement that must not become a number."""


# Pure parts: exponents, verdicts and the table.

def exponent(work_n, work_kn, k):
    """The empirical exponent of WORK_N at N growing to WORK_KN at K*N."""
    return math.log(work_kn / work_n) / math.log(k)


def slope(work_n, work_kn, probe):
    """The instructions WORK_N grows by to WORK_KN per unit of PROBE's N and
    per step: a batch probe's body runs once, whatever its :steps."""
    steps = probe.get('steps', 1) if probe['gui'] else 1
    return (work_kn - work_n) / ((probe['k'] - 1) * probe['n'] * steps)


def stack_growth(marks):
    """The spread of a :stack probe's room marks, in bytes (0 without marks)."""
    return max(marks) - min(marks) if marks else 0


def verdict(probe, small, large):
    """PROBE's row from its N and K*N results: status PASS, KNOWN or FAIL."""
    row = {'name': probe['name'], 'n': probe['n'], 'k': probe['k'], 'budget': probe['budget'],
           'known': probe.get('known'), 'gui': probe['gui']}
    work_n, work_kn = small.get('instructions'), large.get('instructions')
    if work_n is None or work_kn is None:
        return {**row, 'status': 'FAIL', 'reason': 'no instruction counter (romacs-instructions is nil)'}
    row.update(work_n=work_n, work_kn=work_kn)
    disturbed = small.get('disturbed', 0) + large.get('disturbed', 0)
    if disturbed:
        row['disturbed'] = disturbed
    if work_n < MIN_WORK:
        return {**row, 'status': 'FAIL', 'reason': f'body does {work_n} instructions at N, under {MIN_WORK}'}
    if work_kn <= 0:
        return {**row, 'status': 'FAIL', 'reason': f'body does {work_kn} instructions at K*N'}
    row['exponent'] = round(exponent(work_n, work_kn, probe['k']), 3)
    problems = []
    if probe.get('slope') is not None:
        row.update(slope=round(slope(work_n, work_kn, probe), 2), slope_budget=probe['slope'])
        if row['slope'] > probe['slope']:
            problems.append(f"slope {row['slope']} over budget {probe['slope']} instructions per unit of N a step")
    elif row['exponent'] > probe['budget']:
        problems.append(f"exponent {row['exponent']} over budget {probe['budget']}")
    if probe.get('stack'):
        row['stack_growth'] = stack_growth(large.get('stack') or [])
        if not large.get('stack'):
            problems.append('no stack marks at K*N')
        elif row['stack_growth'] > STACK_SLACK:
            problems.append(f"native stack room varies by {row['stack_growth']} bytes over the body")
    if probe.get('bytes'):
        bytes_n, bytes_kn = small.get('bytes'), large.get('bytes')
        row.update(bytes_n=bytes_n, bytes_kn=bytes_kn)
        if not (isinstance(bytes_n, int) and bytes_n > 0 and isinstance(bytes_kn, int) and bytes_kn > 0):
            problems.append(f"no bytes read recorded ({bytes_n} vs {bytes_kn})")
        elif bytes_n != bytes_kn:
            problems.append(f"bytes read grew from {bytes_n} at N to {bytes_kn} at K*N")
    if not problems:
        stale = {'reason': 'within budget: its known override can go'} if probe.get('known') else {}
        return {**row, 'status': 'PASS', **stale}
    status = 'KNOWN' if probe.get('known') and all(p.startswith(('exponent', 'slope')) for p in problems) else 'FAIL'
    return {**row, 'status': status, 'reason': '; '.join(problems)}


def overall(rows):
    """PASS unless a row failed or a selected probe has no row."""
    return 'PASS' if rows and all(r['status'] in ('PASS', 'KNOWN') for r in rows) else 'FAIL'


def table(rows):
    """The report as a Markdown table."""
    lines = ['| probe | N | k | work N | work kN | exponent | budget | status |',
             '|---|---|---|---|---|---|---|---|']
    for r in rows:
        work = lambda w: f'{w / 1e6:.1f}M' if isinstance(w, int) else '-'  # noqa: E731
        note = r.get('reason') or ''
        if r.get('known'):
            note = f"{note}; known: {r['known']}" if note else f"known: {r['known']}"
        if 'stack_growth' in r:
            note = f"{note}; stack spread {r['stack_growth']} B" if note else f"stack spread {r['stack_growth']} B"
        if 'bytes_n' in r:
            io = f"bytes {r['bytes_n']} vs {r['bytes_kn']}"
            note = f'{note}; {io}' if note else io
        if 'slope' in r:
            held = f"slope {r['slope']} a unit of N a step"
            note = f'{note}; {held}' if note else held
        if r.get('disturbed'):
            aside = f"{r['disturbed']} idle steps set aside for a paint"
            note = f'{note}; {aside}' if note else aside
        lines.append(f"| {r['name']}{' (gui)' if r.get('gui') else ''} | {r['n']} | {r['k']} | {work(r.get('work_n'))}"
                     f" | {work(r.get('work_kn'))} | {r.get('exponent', '-')}"
                     f" | {'slope ' + str(r['slope_budget']) if 'slope_budget' in r else r['budget']} | {r['status']}"
                     f"{' — ' + note if note else ''} |")
    return '\n'.join(lines) + '\n'


def scaling_lines(text):
    """The JSON objects of TEXT's `SCALING ' lines."""
    return [json.loads(line[len('SCALING '):]) for line in text.splitlines() if line.startswith('SCALING ')]


def step_paints(stderr_text):
    """Paints submitted after each step of a GUI probe: between its step mark
    and the next step mark, or the end mark for the last step.  Submission is
    the evaluator's layout of the step, the work counted; the render
    thread's completion (`paint') may land later under load."""
    counts, current = [], None
    for line in stderr_text.splitlines():
        if not line.startswith('{'):
            continue
        try:
            record = json.loads(line)
        except json.JSONDecodeError:
            continue
        mark = record.get('scaling')
        if mark == 'step':
            counts.append(0)
            current = len(counts) - 1
        elif mark in ('start', 'end'):
            current = None
        elif current is not None and record.get('diagnostic') == 'paint-submitted':
            counts[current] += 1
    return counts


def paints_problem(probe, paints):
    """What is wrong with PAINTS, the paints submitted after each step of
    PROBE: every step paints, and at most a tenth of an :idle probe's do."""
    odd = sum(map(bool, paints)) > IDLE_ODD * probe['steps'] if probe['idle'] else 0 in paints
    if len(paints) != probe['steps'] or odd:
        return f"paints after each of {probe['steps']} {'idle ' if probe['idle'] else ''}steps: {paints}"
    return None


def idle_work(deltas, paints):
    """An :idle probe's work from its steps' instructions DELTAS and the
    paints after each: the steps no paint followed, scaled to all of them
    (None with a step uncounted, or none kept), and how many were set aside."""
    kept = [delta for delta, painted in zip(deltas, paints) if not painted]
    if None in deltas or not kept:
        return None, len(deltas) - len(kept)
    return round(sum(kept) * len(deltas) / len(kept)), len(deltas) - len(kept)


def probe_entry(raw):
    """A probe from `scaling-list''s JSON, nulls and defaults normalised."""
    return {'name': raw['name'], 'n': int(raw['n']), 'k': int(raw.get('k') or 4),
            'budget': float(raw.get('budget') or DEFAULT_BUDGET), 'known': raw.get('known') or None,
            'gui': raw.get('gui') is True, 'steps': int(raw.get('steps') or 1), 'stack': raw.get('stack') is True,
            'bytes': raw.get('bytes') is True,
            'idle': raw.get('idle') is True, 'slope': None if raw.get('slope') is None else float(raw['slope'])}


# Sessions.

def private_env(home, extra=None):
    """A private HOME/XDG/TMPDIR environment with no display. The collector marks
    on the evaluating thread alone, so that thread's instructions are all the work."""
    env = {'PATH': os.environ.get('PATH', '/usr/bin:/bin'), 'HOME': str(home), 'LANG': 'C.UTF-8', 'ROMACS_GC_WORKERS': '1',
           'XDG_CONFIG_HOME': str(home / 'config'), 'XDG_CACHE_HOME': str(home / 'cache'),
           'XDG_DATA_HOME': str(home / 'data'), 'XDG_STATE_HOME': str(home / 'state'), 'TMPDIR': str(home / 'tmp'),
           # Its own, never the user's: no socket or lock of a live session.
           'XDG_RUNTIME_DIR': str(home / 'run')}
    for name in ('ROMACS_RUNTIME_ROOT', 'ROMACS_LISP_DIR', 'ROMACS_GNU_SOURCE', 'ROMACS_GATE_FONTCONFIG'):
        if name in os.environ:
            env[name] = os.environ[name]
    if 'ROMACS_GATE_FONTCONFIG' in env:
        env['FONTCONFIG_FILE'] = env['ROMACS_GATE_FONTCONFIG']
    return {**env, **(extra or {})}


def bounded(what, argv, timeout, **kwargs):
    """ARGV run to its end within TIMEOUT seconds of CPU, its output captured;
    a session that waits without working ends at WALL_FACTOR times that."""
    cpu = max(1, math.ceil(timeout))
    # prlimit, not a preexec_fn: callers run this from a thread pool.
    try:
        done = subprocess.run(['prlimit', f'--cpu={cpu}:{cpu + 1}', '--', *argv], capture_output=True, text=True,
                              timeout=timeout * WALL_FACTOR, **kwargs)
    except subprocess.TimeoutExpired:
        raise Refused(f'{what}: no end after {timeout * WALL_FACTOR:.0f}s, within {cpu}s of CPU: hung') from None
    if done.returncode == -signal.SIGXCPU:
        raise Refused(f'{what}: used its {cpu}s of CPU')
    if done.returncode == -signal.SIGKILL:
        raise Refused(f'{what}: killed (SIGKILL) under a CPU limit of {cpu}s, hard {cpu + 1}s')
    return done


def stored(store):
    """The arguments that name STORE as a session's world store; none for
    HOME's own (the user's cache)."""
    return ['--world-store', str(store)] if store else []


def batch(binary, home, form, timeout, prefix=(), env=None, world=False, loads=(), store=None):
    """Run FORM after loading the scaling helpers and LOADS in a batch session; its
    SCALING lines. WORLD: the session must run from its batch world (STORE's,
    else HOME's), as every measured one does: one from source is another
    regime, not a measure."""
    argv = [*prefix, str(binary), *stored(store), '-Q', '--batch',
            *(arg for load in (PROBES, *loads) for arg in ('-l', str(load))), '--eval', form]
    # A session tells its world mode on stderr only with its diagnostics on.
    env = {**(env or {}), 'ROMACS_DIAGNOSTICS': '1'} if world else env
    done = bounded(form, argv, timeout, env=private_env(home, env), cwd=home)
    lines = scaling_lines(done.stdout)
    if done.returncode != 0 or not lines:
        raise Refused(f'{form}: exit {done.returncode}: {done.stderr.strip()[-600:]}')
    source = next((line for line in done.stderr.splitlines() if line.startswith('romacs-world: {"mode":"source"')), None)
    if world and source:
        raise Refused(f'{form}: ran from source, not its world: {source[:300]}')
    return lines


def make_home(home):
    """HOME's private directories."""
    for sub in ('config', 'cache', 'data', 'state', 'tmp'):
        (home / sub).mkdir(parents=True, exist_ok=True)
    (home / 'run').mkdir(mode=0o700, exist_ok=True)


def prepare(binary, home, timeout, store=None, gui=True):
    """Make HOME, then build the worlds in STORE (else HOME's own): the GUI
    world and the batch world beside it, or with GUI nil the batch world
    alone. --world-build returns once they are built, or waits for a build
    another run of the same STORE started."""
    make_home(home)
    if store:
        # Made here, private as every store is.
        store.mkdir(mode=0o700, parents=True, exist_ok=True)
    build = ['--loadup', '--world-build'] if gui else ['--world-build', '--batch']
    built = bounded('--world-build', [str(binary), *stored(store), *build], timeout, env=private_env(home), cwd=home)
    if built.returncode != 0:
        raise Refused(f'--world-build: exit {built.returncode}: {built.stderr.strip()[-600:]}')


def median_run(results):
    """The result of RESULTS whose instruction count is the median (the
    lower of the middle two of an even number); a result with no count
    sorts first."""
    ordered = sorted(results, key=lambda r: r.get('instructions') if r.get('instructions') is not None else -1)
    return ordered[(len(ordered) - 1) // 2]


def run_batch_probe(binary, home, store, probe, timeout):
    """PROBE's row from batch sessions in HOME at N and K*N, both from STORE's
    world: at each size the median of one session per HEAP_OFFSETS, so that
    where the heap put the probe's objects moves no count."""
    def at(n):
        return median_run([batch(binary, home, f"(scaling-run '{probe['name']} {n} {offset})", timeout,
                                 world=True, store=store)[-1] for offset in HEAP_OFFSETS])
    return verdict(probe, at(probe['n']), at(probe['n'] * probe['k']))


def compositor_env():
    """What ROMACS_HARNESS_WLR_ENV adds to a private compositor's
    environment: `NAME=VALUE' pairs that put it on the host's GPU, where
    Romacs then draws too.  Nothing without it: a software compositor."""
    return dict(pair.split('=', 1) for pair in os.environ.get('ROMACS_HARNESS_WLR_ENV', '').split())


def session_result(tag, returncode, out, stderr_text):
    """What session TAG wrote to OUT, as JSON: refused unless it exited 0
    having written it, with the Lisp error it wrote instead (`scaling--guard')
    as the reason when it did. A file cut short (a session killed while it
    wrote) counts as none."""
    try:
        written = json.loads(out.read_text()) if out.is_file() else None
    except ValueError:
        written = None
    if isinstance(written, dict) and 'error' in written:
        raise Refused(f"{tag}: Lisp error: {written['error']}")
    if returncode != 0 or written is None:
        raise Refused(f'{tag}: exit {returncode}: {stderr_text[-600:]}')
    return written


class Gui:
    """A private headless labwc for --wayland sessions."""

    def __init__(self, binary, home, runtime, timeout):
        import live_oracle as live
        self.live, self.binary, self.home, self.runtime, self.timeout = live, binary, home, runtime, timeout
        (runtime / 'config').mkdir()
        (runtime / 'config' / 'rc.xml').write_text(live.RC_XML)
        self.env = private_env(home, {'XDG_RUNTIME_DIR': str(runtime), 'ROMACS_DIAGNOSTICS': '1',
                                      'WLR_BACKENDS': 'headless', 'WLR_HEADLESS_OUTPUTS': '1',
                                      'WLR_RENDERER': 'pixman', 'WLR_LIBINPUT_NO_DEVICES': '1',
                                      'LIBSEAT_BACKEND': 'noop'})
        labwc = shutil.which(os.environ.get('ROMACS_TEST_LABWC', 'labwc'), path=self.env['PATH'])
        self.log = (home / 'compositor.log').open('w')
        self.compositor = subprocess.Popen([labwc or 'labwc', '-C', str(runtime / 'config')],
                                           env=self.env | compositor_env(), stdout=self.log, stderr=self.log)
        deadline = time.monotonic() + timeout
        while not any(p.is_socket() for p in runtime.glob('wayland-*')):
            if self.compositor.poll() is not None or time.monotonic() > deadline:
                raise Refused('private compositor failed')
            time.sleep(.05)
        self.socket = next(p for p in runtime.glob('wayland-*') if p.is_socket())
        self.env['WAYLAND_DISPLAY'] = self.socket.name
        randr = shutil.which(os.environ.get('ROMACS_TEST_WLR_RANDR', 'wlr-randr'), path=self.env['PATH'])
        subprocess.run([randr or 'wlr-randr', '--output', 'HEADLESS-1', '--custom-mode', '1600x1000'],
                       env=self.env, check=True, timeout=15, stdout=subprocess.DEVNULL)

    def session(self, tag, form, loads=(), env=None, prefix=(), wait=None):
        """A fresh --loadup session named TAG that loads the scaling helpers and LOADS
        and evaluates FORM of a file name, which writes that file and ends
        the session: what it wrote, as JSON, and the session's stderr.
        Refused unless it exits 0 having written the file within WAIT
        seconds (a fifth of the batch sessions' bound unless given)."""
        out = self.home / 'tmp' / f'{tag}.json'
        out.unlink(missing_ok=True)
        stderr = self.home / f'{tag}.stderr'
        argv = [*prefix, str(self.binary), '-Q', '--loadup', *(arg for load in (PROBES, *loads) for arg in ('-l', str(load))),
                '--eval', form(out)]
        # Append mode: the session's marks append to the same file.
        with stderr.open('a') as log:
            proc = subprocess.Popen(argv, env={**self.env, **(env or {})}, cwd=self.home, stdin=subprocess.DEVNULL,
                                    stdout=subprocess.DEVNULL, stderr=log)
            try:
                proc.wait(timeout=wait or self.timeout / 5)
            except subprocess.TimeoutExpired:
                raise Refused(f"{tag}: GUI session timed out: {stderr.read_text(errors='replace')[-600:]}") from None
            finally:
                self.live.stop(proc)
        text = stderr.read_text(errors='replace')
        return session_result(tag, proc.returncode, out, text), text

    def measure(self, probe, n):
        """The steps' instructions of PROBE at N in a fresh --loadup session,
        refused unless the host submitted a paint after every step; an :idle
        probe's are those of the steps no paint followed (`idle_work'),
        refused when a paint followed more than a tenth of them."""
        tag = f"{probe['name']}-{n}"
        result, stderr = self.session(tag, lambda out: f'(scaling-gui-start (quote {probe["name"]}) {n} "{out}")')
        paints = step_paints(stderr)
        problem = paints_problem(probe, paints)
        if problem:
            raise Refused(f'{tag}: {problem}')
        if not probe['idle']:
            return result
        work, disturbed = idle_work(result.get('steps') or [None], paints)
        return {**result, 'instructions': work, 'disturbed': disturbed}

    def close(self):
        self.live.stop(self.compositor)
        self.log.close()


def run_gui_probes(binary, homes, probes, timeout):
    """PROBES' rows, by name: one compositor per HOME, side by side, each
    taking the next probe when it is done with one."""
    runtime = Path(os.environ.get('XDG_RUNTIME_DIR', '/run/user/1000'))
    waiting, rows = queue.Queue(), {}
    for probe in probes:
        waiting.put(probe)

    def worker(home):
        with tempfile.TemporaryDirectory(prefix='scaling-', dir=runtime) as temporary:
            Path(temporary).chmod(0o700)
            gui = Gui(binary, home, Path(temporary), timeout)
            try:
                while True:
                    try:
                        probe = waiting.get_nowait()
                    except queue.Empty:
                        return
                    try:
                        rows[probe['name']] = verdict(probe, *(gui.measure(probe, n) for n in (probe['n'], probe['n'] * probe['k'])))
                    except (Refused, RuntimeError, OSError, ValueError) as error:
                        rows[probe['name']] = refused(probe, error)
            finally:
                gui.close()
    with concurrent.futures.ThreadPoolExecutor(max_workers=len(homes)) as pool:
        for done in [pool.submit(worker, home) for home in homes[:max(1, len(probes))]]:
            done.result()
    return rows


def refused(probe, error):
    return {'name': probe['name'], 'n': probe['n'], 'k': probe['k'], 'budget': probe['budget'],
            'known': probe.get('known'), 'gui': probe['gui'], 'status': 'FAIL', 'reason': str(error)}


def record(binary, home, store, row, output, timeout):
    """A call-graph profile of ROW's probe body at K*N, its top inclusive symbols.
    perf starts disabled; the probe enables it around the body alone."""
    data = output / f"{row['name']}.perf.data"
    fifo = home / 'tmp' / f"{row['name']}.perf-ctl"
    os.mkfifo(fifo)
    form = f"(scaling-run '{row['name']} {row['n'] * row['k']})"
    try:
        batch(binary, home, form, timeout, env={'SCALING_PERF_CTL': str(fifo)}, store=store,
              prefix=('perf', 'record', '-q', '-D', '-1', '--control', f'fifo:{fifo}', '-e', 'instructions:u',
                      '--call-graph', 'fp', '-o', str(data), '--'))
        report = subprocess.run(['perf', 'report', '-i', str(data), '--stdio', '--children', '--percent-limit', '3',
                                 '--sort', 'symbol', '-g', 'none'], capture_output=True, text=True, timeout=timeout)
    except (Refused, subprocess.TimeoutExpired, OSError) as error:
        return f'record failed: {error}'
    finally:
        fifo.unlink(missing_ok=True)
    text = '\n'.join(' '.join(line.split()) for line in report.stdout.splitlines()
                     if line.strip() and not line.startswith('#'))
    (output / f"{row['name']}.callgraph.txt").write_text(text + '\n')
    return text


def default_jobs():
    return min(16, max(4, (os.cpu_count() or 4) // 2))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--binary', required=True, type=Path)
    parser.add_argument('--output', required=True, type=Path)
    parser.add_argument('--only', nargs='*', default=None)
    parser.add_argument('--mode', choices=('all', 'batch', 'gui'), default='all')
    parser.add_argument('--jobs', type=int, default=default_jobs())
    parser.add_argument('--record', action='store_true')
    parser.add_argument('--timeout', type=float, default=300, help='CPU seconds per batch session')
    args = parser.parse_args()
    args.output = args.output.resolve()
    args.output.mkdir(parents=True)
    binary = args.binary.resolve()
    # One HOME per job: probes run side by side never share one (files,
    # locks, sockets). The batch world serves every HOME, so one store holds
    # it for all; each HOME's GUI world is in that HOME's own store. A job's
    # probes run one after another.
    homes = [args.output / f'home-{job}' for job in range(max(1, args.jobs))]
    home = homes[0]
    store = args.output / 'worlds'
    report = {'binary': str(binary), 'probes_file': str(PROBES), 'status': 'FAIL', 'rows': []}
    started = time.monotonic()
    try:
        discovery = args.output / 'discovery'
        prepare(binary, discovery, args.timeout, store, gui=False)
        probes = [probe_entry(raw) for raw in
                  batch(binary, discovery, '(scaling-list)', args.timeout, store=store)]
        for h in homes:
            make_home(h)
        if args.mode != 'batch':
            with concurrent.futures.ThreadPoolExecutor(max_workers=len(homes)) as pool:
                list(pool.map(lambda h: prepare(binary, h, args.timeout), homes))
        free = queue.Queue()
        for h in homes:
            free.put(h)

        def run_in_own_home(probe):
            own = free.get()
            try:
                return run_batch_probe(binary, own, store, probe, args.timeout)
            finally:
                free.put(own)
        if args.only is not None:
            unknown = set(args.only) - {p['name'] for p in probes}
            if unknown:
                raise Refused(f'no such probes: {sorted(unknown)}')
            probes = [p for p in probes if p['name'] in args.only]
        batch_probes = [p for p in probes if not p['gui'] and args.mode != 'gui']
        gui_probes = [p for p in probes if p['gui'] and args.mode != 'batch']
        rows = {}
        with concurrent.futures.ThreadPoolExecutor(max_workers=args.jobs) as pool:
            futures = {pool.submit(run_in_own_home, p): p for p in batch_probes}
            for future, probe in futures.items():
                try:
                    rows[probe['name']] = future.result()
                except Refused as error:
                    rows[probe['name']] = refused(probe, error)
        if gui_probes:
            rows.update(run_gui_probes(binary, homes, gui_probes, args.timeout))
        report['rows'] = [rows[p['name']] for p in batch_probes + gui_probes]
        if args.record:
            for row in report['rows']:
                if row['status'] != 'PASS' and not row.get('gui') and 'exponent' in row:
                    row['callgraph'] = record(binary, home, store, row, args.output, args.timeout)
        report['status'] = overall(report['rows'])
    except (Refused, subprocess.SubprocessError, OSError) as error:
        report['error'] = str(error)
    report['seconds'] = round(time.monotonic() - started, 1)
    (args.output / 'report.json').write_text(json.dumps(report, indent=1) + '\n')
    text = table(report['rows'])
    (args.output / 'table.md').write_text(text)
    print(text, end='')
    print(f"{report['status']} in {report['seconds']}s{': ' + report['error'] if 'error' in report else ''}")
    return 0 if report['status'] == 'PASS' else 1


if __name__ == '__main__':
    raise SystemExit(main())
