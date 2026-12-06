"""Shared pure helpers, constants, perf counter parsers, and process runners for perfbench."""
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import statistics
import subprocess
import sys
import tempfile
import threading
import time

HERE = Path(__file__).resolve().parent
HARNESS = HERE.parent
for _path in (str(HERE), str(HARNESS), str(HARNESS / 'bench')):
    if _path not in sys.path:
        sys.path.insert(0, _path)
REPO = HERE.parents[3]
if str(REPO / 'tools/lib') not in sys.path:
    sys.path.insert(0, str(REPO / 'tools/lib'))

import headline  # noqa: E402
import headline_counters  # noqa: E402
import parity_live  # noqa: E402
import readme  # noqa: E402
import real_init  # noqa: E402
import treesit_grammars  # noqa: E402

PIN = '45b0f7699df36b3849edc3bdef37d4cb9e75b9ea'
# Upstream master: the whole-history row counts GNU's commits and no others,
# and PIN carries a branch's on top of them.
UPSTREAM = 'b28750b822dc45ffdceda3ea44a3c8b93f4e5a6b'
TREE = f'emacs-{PIN[:8]}'
PINNED = {
    'src/fileio.c': '0705ed5b4f93c71a45937d7de737bb54d4ae3c5cef1e565da779f4875f560c92',
    'lisp/subr.el': '55f8319dc1689044b128768c3372db6664397d61afda284bac941c687130bf32',
    'etc/ORG-NEWS': 'd12389d6044a8170912d77536363779b03509075201b0bb814d7e7874ab296b3',
    'src/xdisp.c': '1f2a3df29de9047bfa4b507528c98868cda4d964cbd13711c60ae47d4cbeb346',
}
DIR_FILES, DIR_MTIME = 5000, 1767225600  # 2026-01-01T00:00:00Z
DRIVER = HERE / 'perfbench.el'
LOADED_LISP = HERE / 'perfbench-loaded.el'
GUI_LISP = HERE / 'perfbench-gui.el'
HEADLINE_LISP = HERE / 'perfbench-headline.el'
HEADLINE_GUI = HERE / 'perfbench-headline-gui.el'
HEADLINE_STREAM = HERE / 'perfbench-headline-stream.el'
SESSION_LISP = HERE / 'perfbench-session.el'
PEAK_RSS = HERE / 'peak-rss.py'
HEADLINE_TIMEOUT = 90
HEADLINE_BATCH_TIMEOUT = 45
HEADLINE_LARGE_STREAM_SETUP_TIMEOUT = 600

# The C rows that call c-mode: GNU's CC Mode, which most GNU users run, against
# Romacs's c-mode, which is c-ts-mode.  A reference; c-ts-mode compares.
CC_REFERENCE = 'GNU cc-mode (reference)'

# GNU ELPA's elisp-benchmarks, the suite GNU evaluates native compilation
# with: (version, tarball URL, its SHA-256, member files).
ELB = ('1.16', 'https://elpa.gnu.org/packages/elisp-benchmarks-1.16.tar',
       'e222500d387152bdf3d5a178681071ddf4d9921adf73f97adc3942f3135aad6c', 17)
# The members the lisp area runs: a parser, objects and byte packing, each a
# few seconds; `--only elb' or `--only elisp' runs every member.
ELB_DEFAULT = ('smie', 'eieio', 'pack-unpack')
# (column, engine, how it loads the member files); gnu_native only when
# the GNU engine has native compilation, neomacs only with --neomacs.
ELB_COLUMNS = (('gnu', 'gnu', 'elc'), ('gnu_native', 'gnu', 'eln'), ('romacs', 'romacs', 'store'),
               ('neomacs', 'neomacs', 'elc'))
# An error a run reported instead of signalling: the byte compiler's, or
# the suite's demoted load and run errors.
ELB_ERROR = re.compile(r'(?:^|: )(Error(?: loading| running)?: .*)', re.M)

ENGINE_NAMES = {'gnu': 'GNU', 'gnu_native': 'GNU native', 'romacs': 'Romacs', 'neomacs': 'neomacs'}
ELB_SUMMARIES = ('elb geometric mean', 'elb median')
RATIOS = ('wall_ratio', 'instructions_ratio', 'native_wall_ratio', 'native_instructions_ratio',
          'neomacs_wall_ratio', 'neomacs_instructions_ratio')

# Address space for a neomacs batch run, some fifty times what one needs.
# Romacs reserves a large arena and is not limited this way.
NEOMACS_MEMORY = 8 << 30
# What an installation ships beside its binary (tools/package-release's
# share/romacs): the fonts too, which a session registers from its runtime
# tree and goes without, silently, when they are missing.
INSTALL_TREES = ('lisp', 'etc', 'assets/fonts')
LISP_JOBS = 8  # compile processes at a time, staging an installation
# The programs a release puts beside romacs-vm-gui (tools/package-release),
# found there by a session (its keeper, its agents' supervisor and relay).
COMPANIONS = ('romacs-keeper', 'romacs-mcp', 'romacs-agent-host', 'romacs-mail')


class Refused(Exception):
    """A workload that cannot run here, with the reason; not a number."""


SESSION_FAILURES = (Refused, TimeoutError, parity_live.LispError, RuntimeError, OSError, ValueError,
                    subprocess.SubprocessError)


def median(values):
    values = [v for v in values if v is not None]
    return statistics.median(values) if values else None


def ratio(romacs, gnu):
    """ROMACS over GNU; none when either is missing or not above zero, a count
    its setup or idle floor swallowed, whose ratio would mean nothing."""
    return romacs / gnu if romacs is not None and gnu is not None and romacs > 0 and gnu > 0 else None


def change(new, old):
    return (new - old) / old if new is not None and old else None


def geomean(values):
    """The geometric mean of positive VALUES, or None if one is missing."""
    values = list(values)
    if not values or any(v is None or v <= 0 for v in values):
        return None
    return statistics.geometric_mean(values)


def scaled(value, unit):
    if value is None:
        return '-'
    if unit == 'instructions':
        for limit, suffix in ((1e9, 'G'), (1e6, 'M'), (1e3, 'k')):
            if abs(value) >= limit:
                return f'{value / limit:.3g}{suffix}'
        return f'{value:.0f}'
    for limit, suffix in ((1, 's'), (1e-3, 'ms'), (1e-6, 'us')):
        if abs(value) >= limit:
            return f'{value / limit:.3g} {suffix}'
    return f'{value * 1e9:.3g} ns'


def times(value):
    return '-' if value is None else f'{value:.2f}x'


def percent(value):
    return '-' if value is None else f'{value * 100:+.1f}%'


def stat_instructions(text):
    """instructions:u from `perf stat -x,' TEXT; None unless counted all the time."""
    for line in text.splitlines():
        fields = line.split(',')
        if len(fields) > 4 and fields[2].startswith('instructions') and fields[0].isdigit():
            return int(fields[0]) if fields[4] in ('100.00', '') else None
    return None


def perfbench_line(text):
    """The driver's PERFBENCH plist as a dict, or None."""
    for line in text.splitlines():
        if line.startswith('PERFBENCH ('):
            items = parity_live.read_sexp(line[len('PERFBENCH '):])
            return {str(items[i]).lstrip(':'): items[i + 1] for i in range(0, len(items) - 1, 2)}
    return None


def count(fields):
    """One thread's count: counted all the time it ran, or 0 for a thread
    that never ran; None for a counter that was not scheduled."""
    value, running, share = fields[1], fields[4], fields[5]
    if share != '100.00':
        return None
    if value.isdigit():
        return int(value)
    return 0 if value == '<not counted>' and running == '0' else None


def thread_instructions(text, required=()):
    """instructions:u of `perf stat --per-thread -x,' TEXT, less llvmpipe's
    threads; a thread that never ran (<not counted>) counts 0. REQUIRED
    process leaders must appear in the report."""
    fields = [f for f in (line.split(',') for line in text.splitlines())
              if len(f) > 5 and f[3].startswith('instructions') and not f[0].startswith('llvmpipe-')]
    if not set(map(str, required)) <= {f[0].rpartition('-')[-1] for f in fields}:
        return None
    counts = [count(f) for f in fields]
    return sum(counts) if counts and None not in counts else None


def less_llvmpipe(total, script, stats):
    """TOTAL, a run's instructions:u, less llvmpipe's threads' share: the
    periods of their samples in SCRIPT, the `perf script -F comm,period' of
    a `perf record -c' around the run.  None without TOTAL, without a sample,
    or when STATS, the recording's `perf report --stats', shows a sample
    throttled or lost."""
    if total is None or re.search(r'^\s*(THROTTLE|LOST\w*) events:\s*[1-9]', stats, re.M):
        return None
    samples = [line.rsplit(None, 1) for line in script.splitlines() if line.strip()]
    llvmpipe = sum(int(period) for comm, period in samples if comm.lstrip().startswith('llvmpipe-'))
    return total - llvmpipe if samples else None


def first_paint(log):
    """Seconds from exec to the first paint, from --trace-latency's phases."""
    for line in log.splitlines():
        if line.startswith('romacs-startup: '):
            phase = json.loads(line[len('romacs-startup: '):])
            if phase.get('phase') == 'first-paint':
                return phase['at_ms'] / 1000
    return None


def manifest(entries):
    return hashlib.sha256(json.dumps(sorted(entries)).encode()).hexdigest()


def directory_manifest(directory):
    return manifest([(p.name, p.read_text(), int(p.stat().st_mtime)) for p in directory.iterdir()])


EXPECTED_D5000 = manifest([(f'file-{n:04}.txt', 'x\n', DIR_MTIME) for n in range(DIR_FILES)])


def row(name, group, unit, gnu, romacs, runs, note=''):
    """GNU's and Romacs's {instructions, wall, check, ...} for one workload."""
    return {'row': name, 'group': group, 'unit': unit, 'runs': runs, 'gnu': gnu, 'romacs': romacs, 'note': note}


def with_neomacs(made, engines):
    """MADE with neomacs's figures from ENGINES, when it ran with them, and
    what its note should say of them."""
    figures = engines.get('neomacs')
    if figures is None:
        return made
    made['neomacs'] = figures
    if figures.get('failed'):
        made['note'] += f'; neomacs: {figures["failed"]}'
    elif figures.get('check') != (engines.get('gnu') or {}).get('check'):
        made['note'] += f'; neomacs result differs: {figures.get("check")!r}'
    return made


def check_note(engines, note=''):
    """NOTE, saying so when GNU's and Romacs's results differ; a row one of
    them has no figures for compares nothing."""
    if 'gnu' not in engines or 'romacs' not in engines:
        return note
    gnu, romacs = engines['gnu'].get('check'), engines['romacs'].get('check')
    if gnu != romacs:
        note = f'{note}; result differs: GNU {gnu!r}, Romacs {romacs!r}'.lstrip('; ')
    return note


def compiled_loads(samples):
    """(the files SAMPLES loaded, those no artifact ran): each sample's
    :loaded against the sources of the artifacts its run used.  The
    harness's own Lisp and the init it writes read as source in both
    engines and do not count."""
    def real(names):
        return {os.path.realpath(name) for name in names or ()}
    harness = os.path.realpath(HARNESS) + os.sep
    loaded = {name for s in samples for name in real(s['loaded'])
              if not name.startswith(harness) and not name.endswith('/.config/romacs/init.el')}
    missed = {name for s in samples for name in real(s['loaded']) - real(s['compiled']) if name in loaded}
    return loaded, missed


def store_note(samples):
    """What SAMPLES' runs show of the compiled store, for a row's note."""
    loaded, missed = compiled_loads(samples)
    note = f'Romacs: compiled store, {len(loaded) - len(missed)} of {len(loaded)} loads compiled'
    if missed:
        names = sorted(Path(name).name for name in missed)
        more = f' and {len(names) - 6} more' if len(names) > 6 else ''
        note += f', read as source: {", ".join(names[:6])}{more}'
    published = sum(s['published'] for s in samples)
    if published:
        note += f', {published} artifacts compiled during this row'
    unreported = sum(1 for s in samples if s.get('unreported'))
    if unreported:
        note += f', loads not checked in {unreported} of {len(samples)} runs'
    return note


def store_marks(store):
    """Where STORE stands now: how far its use logs run, and the time, set
    back past the file system's coarse clock, whose mtimes lag this one's."""
    return {'logs': {log: log.stat().st_size for log in store.glob('*/use.log')}, 'at': time.time_ns() - 20_000_000}


def store_since(store, marks):
    """What STORE gained since MARKS: `compiled', the sources of the artifacts
    its use logs add, and `published', the artifacts written since."""
    used, compacted = set(), 0
    for log in store.glob('*/use.log'):
        text, mark = log.read_bytes(), marks['logs'].get(log, 0)
        compacted += mark > len(text)
        lines = text[mark:].decode(errors='replace').splitlines() if mark <= len(text) else []
        used |= {line.split('\t', 1)[1] for line in lines if '\t' in line}
    written = sum(1 for path in store.glob('*/*/*.rlc') if path.stat().st_mtime_ns >= marks['at'])
    return {'compiled': used, 'published': written + compacted}


def elb_member(samples, setup):
    """One column's figures from SAMPLES (a member's full runs), less SETUP
    (the setup-only runs' instructions); a missing or failed member has no
    figures and says why."""
    if isinstance(samples, str):
        return {'instructions': None, 'wall': None, 'failed': samples}
    errors = [e for s in samples for e in s['errors']]
    if errors:
        return {'instructions': None, 'wall': None, 'failed': f'reported "{errors[0]}"'}
    instructions = median(s['instructions'] for s in samples) - setup
    made = {'instructions': instructions if instructions > 0 else None,
            'wall': median(s['seconds'] for s in samples), 'setup_instructions': setup}
    if instructions <= 0:
        made['note'] = f'instructions not above the setup run\'s ({instructions:+.0f})'
    return made


def elb_note(engines):
    return '; '.join(f'{ENGINE_NAMES[c]}: {v.get("failed") or v["note"]}'
                     for c, v in engines.items() if v.get('failed') or v.get('note'))


def elb_geomean_row(rows, columns, runs):
    """The geometric mean of GNU's .elc column and Romacs's over the members
    both ran; the members left out are named."""
    columns = [c for c in columns if c in ('gnu', 'romacs')]
    complete = [r for r in rows if not any(r[c].get('failed') for c in columns)]
    left_out = [r['row'].removeprefix('elb ') for r in rows if r not in complete]
    engines = {c: {m: geomean(r[c][m] for r in complete) for m in ('instructions', 'wall')} for c in columns}
    note = f'against GNU .elc, over the {len(complete)} of {len(rows)} members both ran'
    if left_out:
        note += f'; left out: {", ".join(left_out)}'
    without = [f'{ENGINE_NAMES[c]} {m}' for c in columns for m in ('instructions', 'wall') if engines[c][m] is None]
    if complete and without:
        note += f'; no mean of {", ".join(without)}: a member has no figure there'
    made = row('elb geometric mean', 'elb', 'run', engines['gnu'], engines['romacs'], runs, note)
    made['load'] = max((r.get('load', 0) for r in rows), default=0)
    return made


def elb_median_row(rows, runs):
    """The row `with_medians' fills in, once the members have their ratios."""
    made = row('elb median', 'elb', 'run', None, None, runs, '')
    made['load'] = max((r.get('load', 0) for r in rows), default=0)
    return made


def with_medians(rows):
    """ROWS with `elb median' given each ratio's median over the members that
    have it, the summary no single member decides."""
    summary = next((r for r in rows if r['row'] == 'elb median'), None)
    if summary is None:
        return rows
    members = [r for r in rows if r['group'] == 'elb' and r['row'] not in ELB_SUMMARIES]
    values = {key: [r[key] for r in members if r.get(key) is not None] for key in RATIOS}
    summary.update({key: median(found) for key, found in values.items()})
    counted = [f'{name} {len(values[key])}' for name, key in (('GNU .elc', 'instructions_ratio'),
                                                                ('GNU native', 'native_instructions_ratio'),
                                                                ('neomacs', 'neomacs_instructions_ratio')) if values[key]]
    summary['note'] = f'median of the per-member ratios, members with instructions figures: {", ".join(counted)}'
    return rows


def load():
    return float(Path('/proc/loadavg').read_text().split()[0])


class LoadWatch:
    """The highest 1-minute load average sampled every few seconds over a call."""

    def __init__(self, interval=2):
        self.interval, self.peak, self.done = interval, load(), threading.Event()

    def during(self, function):
        sampler = threading.Thread(target=self.sample, daemon=True)
        sampler.start()
        try:
            return function()
        finally:
            self.done.set()
            sampler.join()
            self.peak = max(self.peak, load())

    def sample(self):
        while not self.done.wait(self.interval):
            self.peak = max(self.peak, load())


def run(argv, env, cwd, timeout, perf_out=None, memory=None, *, check=False):
    """ARGV in its own process group (killed whole on timeout), under perf
    stat when PERF_OUT is a path, with at most MEMORY bytes of address space
    when given: (stdout+stderr text, wall, instructions)."""
    if perf_out is not None:
        argv = ['perf', 'stat', '-x,', '-e', 'instructions:u', '-o', str(perf_out), '--', *argv]
    if memory:  # outermost, so perf does not count it; no Python runs in the child, as this has threads
        argv = ['prlimit', f'--as={memory}', '--', *argv]
    started = time.time()
    process = subprocess.Popen(argv, env=env, cwd=cwd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                               stderr=subprocess.STDOUT, text=True, errors='replace', start_new_session=True)
    try:
        output, _ = process.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGKILL)
        process.communicate()
        raise Refused(f'timed out after {timeout}s: {" ".join(Path(str(a)).name for a in argv[-4:])}')
    if check and process.returncode:
        lines = output.strip().splitlines()
        detail = next((line for line in lines if line.startswith(('Error:', 'Debugger entered'))), None)
        if detail is None:
            detail = '\n'.join(lines[-5:])
        raise Refused(f'editor exited {process.returncode}: {detail}')
    wall = time.time() - started
    instructions = stat_instructions(Path(perf_out).read_text()) if perf_out is not None else None
    return output, wall, instructions


def private_env(base, name, extra):
    """A fresh private HOME/XDG/TMPDIR environment under BASE."""
    home = Path(tempfile.mkdtemp(prefix=f'{name}-', dir=base))
    for directory in ('.config', '.cache', '.local/share', '.local/state', 'tmp'):
        (home / directory).mkdir(parents=True)
    return {'PATH': os.environ['PATH'], 'HOME': str(home), 'LANG': 'C.UTF-8', 'ROMACS_DIAGNOSTICS': '1', 'TMPDIR': str(home / 'tmp'),
            'XDG_CONFIG_HOME': str(home / '.config'), 'XDG_CACHE_HOME': str(home / '.cache'),
            'XDG_DATA_HOME': str(home / '.local/share'), 'XDG_STATE_HOME': str(home / '.local/state'),
            **extra}


def git(*args, cwd=None, timeout=300):
    return subprocess.run(['git', *args], cwd=cwd, check=True, capture_output=True, text=True,
                          timeout=timeout).stdout


def package_of(path):
    """The pacman package that owns PATH, as NAME VERSION; None without one."""
    try:
        asked = subprocess.run(['pacman', '-Qo', path], capture_output=True, text=True, timeout=30)
    except OSError:
        return None
    found = re.search(r'is owned by (.+)$', asked.stdout.strip())
    return found[1] if found else None


def gnu_build(gnu):
    """What GNU, a binary this run compares with, is: an upgrade moves it, so
    each run records its version, commit, package and native compilation."""
    form = ('(princ (format "%S" (list emacs-version emacs-repository-version'
            ' (and (fboundp (quote native-comp-available-p)) (native-comp-available-p) t))))')
    env = {k: v for k, v in os.environ.items() if k != 'LD_LIBRARY_PATH'}
    asked = subprocess.run([gnu, '-Q', '--batch', '--eval', form], env=env, capture_output=True, text=True, timeout=60,
                           stdin=subprocess.DEVNULL)
    version, commit, native = parity_live.read_sexp(asked.stdout.strip().splitlines()[-1])
    return {'path': gnu, 'version': version, 'commit': commit, 'native': bool(native), 'package': package_of(gnu),
            'sha256': hashlib.sha256(Path(gnu).resolve().read_bytes()).hexdigest()}


def neomacs_build(args):
    """What --neomacs is: its version, the program it runs and that program's
    SHA-256, and the commit given for it, which it does not report itself."""
    path = Path(args.neomacs).expanduser()
    text = path.read_bytes()
    found = re.search(rb'"(/[^"\s]+\.neomacs-wrapped)"', text) if text.startswith(b'#!') else None
    program = Path(found[1].decode()) if found else path.resolve()
    version = subprocess.run([str(path), '--version'], capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
    return {'path': str(path), 'program': str(program), 'sha256': hashlib.sha256(program.read_bytes()).hexdigest(),
            'version': version.stdout.split('\n', 1)[0].strip(), 'commit': args.neomacs_commit}


__all__ = [
    'CC_REFERENCE', 'COMPANIONS', 'DIR_FILES', 'DIR_MTIME', 'DRIVER', 'ELB', 'ELB_COLUMNS',
    'ELB_DEFAULT', 'ELB_ERROR', 'ELB_SUMMARIES', 'ENGINE_NAMES', 'EXPECTED_D5000', 'GUI_LISP',
    'HARNESS', 'HEADLINE_BATCH_TIMEOUT', 'HEADLINE_GUI', 'HEADLINE_LARGE_STREAM_SETUP_TIMEOUT',
    'HEADLINE_LISP', 'HEADLINE_STREAM', 'HEADLINE_TIMEOUT', 'HERE', 'INSTALL_TREES', 'LISP_JOBS',
    'LOADED_LISP', 'LoadWatch', 'NEOMACS_MEMORY', 'PEAK_RSS', 'PIN', 'PINNED', 'RATIOS', 'REPO',
    'Refused', 'SESSION_FAILURES', 'SESSION_LISP', 'TREE', 'UPSTREAM', 'change', 'check_note',
    'compiled_loads', 'count', 'directory_manifest', 'elb_geomean_row', 'elb_median_row',
    'elb_member', 'elb_note', 'first_paint', 'geomean', 'git', 'gnu_build', 'headline',
    'headline_counters', 'less_llvmpipe', 'load', 'manifest', 'median', 'neomacs_build',
    'package_of', 'parity_live', 'percent', 'perfbench_line', 'private_env', 'ratio', 'readme',
    'real_init', 'row', 'run', 'scaled', 'stat_instructions', 'store_marks', 'store_note',
    'store_since', 'thread_instructions', 'times', 'treesit_grammars', 'with_medians',
    'with_neomacs',
]
