"""Batch workloads: startup, commands, syntax, Lisp micro/uncompiled, elisp-benchmarks, and headline batch."""
import hashlib
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import traceback
import urllib.request

import common
import staging

# (row, batch workload, areas)
BATCH = [
    ('startup -Q --batch', 'startup', ('startup',)),
    ('dired 5000 files', 'dired-5000', ('find-file',)),
    ('occur xdisp.c', 'occur-xdisp', ('search', 'xdisp.c')),
    ('project-find-regexp repo', 'project-find-regexp', ('search',)),
    ('describe-function find-file', 'describe-function', ('commands',)),
    ('shell-command 20 runs', 'shell-command', ('commands',)),
    ('font-lock-ensure ORG-NEWS', 'font-lock-org-news', ('font-lock', 'org')),
]

# The syntax-ppss lane's rig: (file, its path in the tree, mode); each
# operation's row is named `OPERATION FILE MODE', c-mode's `OPERATION FILE
# CC_REFERENCE'.
SYNTAX_FILES = [
    ('subr.el', 'lisp/subr.el', 'emacs-lisp-mode'),
    ('fileio.c', 'src/fileio.c', 'c-mode'), ('xdisp.c', 'src/xdisp.c', 'c-mode'),
    ('fileio.c', 'src/fileio.c', 'c-ts-mode'), ('xdisp.c', 'src/xdisp.c', 'c-ts-mode'),
]
# (operation, row prefix, areas, what it does); perfbench.el's `perfbench--syntax'.
SYNTAX_OPS = [
    ('syntax-ppss', 'syntax-ppss', ('syntax',), '10 edits near the start, each then (syntax-ppss (point-max))'),
    ('scan-lists', 'scan-lists', ('syntax',), '500 times out of the top-level form around the middle, both ways'),
    ('forward-comment', 'forward-comment', ('syntax',), "1000 times over the file's leading comments and back"),
    ('key', 'key in the middle', ('syntax', 'typing', 'font-lock'),
     '20 self-inserted keys, each line refontified and its paren shown'),
    ('font-lock-ensure', 'font-lock-ensure', ('syntax', 'font-lock'), 'the whole buffer, the mode just turned on'),
]
# Whose time says nothing a cheaper row does not: fileio.c's c-mode font-lock-ensure.
SYNTAX_LEFT_OUT = {('font-lock-ensure', 'xdisp.c', 'c-mode')}


def syntax_rows():
    """(row, file, path, mode, operation, areas, what) of every syntax row."""
    return [(f'{prefix} {name} {common.CC_REFERENCE if mode == "c-mode" else mode}', name, path, mode, op,
             (*areas, mode, name), what)
            for name, path, mode in SYNTAX_FILES for op, prefix, areas, what in SYNTAX_OPS
            if (op, name, mode) not in SYNTAX_LEFT_OUT]


MICRO_N = 1_000_000
MICRO_HEAD = (
    ';;; -*- lexical-binding: t -*-\n(require (quote cl-lib))\n(defun m-id (x) x)\n'
    '(defun m-add3 (x a b) (+ x a b))\n(defvar m-v (vector 1 2 3 4 5 6 7 8 9 10))\n'
    '(defvar m-fr (lambda (&rest xs) xs))\n(defvar m-s (list "a" "b" "c" "d" "e" "f" "g" "h" "i" "j"))\n'
    '(defvar m-h (let ((h (make-hash-table))) (dotimes (k 1000) (puthash k k h)) h))\n'
    "(defvar m-al (mapcar (lambda (k) (cons k k)) '(a b c d e f g h i j)))\n"
    "(defvar m-pl '(:a 1 :b 2 :c 3 :d 4 :e 5 :f 6 :g 7 :h 8 :i 9 :j 10))\n"
    '(defun m-run (n) (let ((i 0) (a 1) (b 2) (c 3) (d 4) (s 0) (l (list 1 2 3 4 5 6 7 8 9 10))'
    ' (f0 (lambda (x) x)) (f1 nil) (f2 nil) (f4 nil)) (setq f1 (let ((a a)) (lambda (x) (+ x a))))'
    ' (setq f2 (let ((a a) (b b)) (lambda (x) (+ x a b)))) (setq f4 (let ((a a) (b b) (c c) (d d))'
    ' (lambda (x) (+ x a b c d)))) (list a b c d s l f0 f1 f2 f4) (while (< i n) BODY (setq i (1+ i))) s))\n'
)
MICRO_LOOP = 'nil'
MICRO = [
    ('micro named call', '(m-id i)'),
    ('micro closure call', '(funcall f0 i)'),
    ('micro mapcar 10', '(mapcar f0 l)'),
    ('micro dolist + funcall 10', '(dolist (x l) (funcall f0 x))'),
    ('prim gethash', '(gethash (% i 1000) m-h)'),
    ('prim puthash', '(puthash (% i 1000) i m-h)'),
    ('prim assq', "(assq 'j m-al)"),
    ('prim plist-get', '(plist-get m-pl :j)'),
    ('prim format', '(format "%d-%s" i "x")'),
    ('prim concat', '(concat (car m-s) "_row")'),
    ('prim string-match', '(string-match "_\\\\([a-z]+\\\\)_" "glyph_row_struct")'),
    ('prim intern', '(intern "glyph_row")'),
    ('prim insert + delete-char', '(let ((buffer-undo-list t)) (insert "x") (delete-char -1))'),
]
UNCOMPILED = [
    ('uncompiled arithmetic', '(setq s (+ s (% i 97)))'),
    ('uncompiled named call', '(m-id i)'),
    ('uncompiled dolist 10', '(dolist (x l) (setq s (+ s x)))'),
]


class Batch:
    """Both engines' `-Q --batch' on the driver, in one private tree each."""

    def __init__(self, ctx):
        self.ctx = ctx
        self.env = {name: common.private_env(ctx.work, f'batch-{name}', extra) for name, extra in ctx.engine_env.items()}
        self.setups, self.warmed = {}, set()
        self.world_ceiling = staging.prepare_batch_world(ctx, self.env['romacs']) if ctx.store else None

    def check_world(self, engine):
        """Refuse the run just made if it left Romacs's batch world stale."""
        if engine != 'romacs' or not self.world_ceiling:
            return
        if staging.boot_instructions(self.ctx, self.env['romacs']) >= self.world_ceiling:
            staging.wait_for_world(self.ctx, self.env['romacs'], self.world_ceiling)
            raise common.Refused('romacs: the run left its batch world stale')

    def once(self, engine, workload, skip=False, extra=None, *, timeout=900, headline_run=False, rss=False):
        env = {**self.env[engine], 'PERFBENCH_WORKLOAD': workload, 'PERFBENCH_FIXTURES': str(self.ctx.fixtures),
               **(extra or {})}
        if skip:
            env['PERFBENCH_SKIP'] = '1'
        stat = self.ctx.scratch('.stat')
        argv = [self.ctx.engines[engine], '-Q', '--batch', '-l', str(common.DRIVER)]
        if rss:
            argv = [sys.executable, '-I', str(common.PEAK_RSS), *argv]
        marks = self.ctx.store_marks()
        try:
            options = {'check': True} if headline_run else {}
            output, wall, instructions = common.run(argv, env, self.ctx.fixtures, timeout, stat,
                                                    self.ctx.memory.get(engine), **options)
        finally:
            stat.unlink(missing_ok=True)
        self.check_world(engine)
        result = common.perfbench_line(output)
        if result is None or (instructions is None and not headline_run):
            self.ctx.log(f'{engine} {workload}', output)
            last = next((line for line in reversed(output.splitlines()) if line.strip()), '')
            raise common.Refused(f'{engine}: no result from {workload}: {last[:160]!r} (see logs)')
        return dict(result, instructions=instructions, process_wall=wall, output=output,
                    **self.ctx.store_since(marks))

    def figures(self, engine, workload, extra=None, setup=None):
        """ENGINE's figures for WORKLOAD with EXTRA's environment."""
        runs, setup = self.ctx.runs, setup or workload
        first, family = {}, (workload, (extra or {}).get('PERFBENCH_MODE'))
        if engine == 'romacs' and self.ctx.store and family not in self.warmed:
            self.warmed.add(family)
            first = self.once(engine, workload, extra=extra)
        full = [self.once(engine, workload, extra=extra) for _ in range(runs)]
        if workload == 'startup':
            return {'instructions': common.median(r['instructions'] for r in full),
                    'wall': common.median(r['process_wall'] for r in full), 'check': None, 'samples': full,
                    'first_use': first.get('published', 0)}
        if (engine, setup) not in self.setups:
            self.setups[engine, setup] = common.median(
                self.once(engine, workload, skip=True, extra=extra)['instructions'] for _ in range(runs))
        skipped = self.setups[engine, setup]
        return {'instructions': common.median(r['instructions'] for r in full) - skipped,
                'wall': common.median(r['seconds'] for r in full), 'check': full[0]['check'],
                'setup_instructions': skipped, 'samples': full, 'first_use': first.get('published', 0)}

    def workload(self, name, workload, extra=None, setup=None, group='batch', what=''):
        engines = {e: self.ctx.attempt(e, lambda e=e: self.figures(e, workload, extra, setup)) for e in self.ctx.compared}
        samples = {e: figures.pop('samples', None) for e, figures in engines.items()}
        note = 'process to exit' if workload == 'startup' else '; '.join(filter(None, [what, 'less its setup']))
        for engine, figures in engines.items():
            if figures.get('instructions') is not None and figures['instructions'] <= 0:
                note += f'; {common.ENGINE_NAMES[engine]}: instructions not above the setup run\'s ({figures["instructions"]:+.0f})'
                figures['instructions'] = None
        if engines['romacs'].get('first_use'):
            note += f'; Romacs: {engines["romacs"]["first_use"]} artifacts compiled on first use, before these runs'
        made = common.row(name, group, 'run', engines['gnu'], engines['romacs'], self.ctx.runs,
                          f'{common.check_note(engines, note)}; {self.ctx.romacs_note(samples["romacs"])}')
        return common.with_neomacs(made, engines)


def syntax_row(batch, name, path, mode, op, what):
    """One syntax operation's row: operations that start warm share a setup."""
    extra = {'PERFBENCH_FILE': f'{common.TREE}/{path}', 'PERFBENCH_MODE': mode, 'PERFBENCH_OP': op}
    setup = f'syntax {path} {mode} {"plain" if op == "font-lock-ensure" else "warm"}'
    return batch.workload(name, 'syntax', extra, setup, 'syntax', what)


def headline_batch_sample(batch, engine, case, path):
    """One fresh batch process and its matched setup-only run."""
    env = {'PERFBENCH_HEADLINE_LISP': str(common.HEADLINE_LISP), 'PERFBENCH_OP': case.operation,
           'PERFBENCH_FILE': str(path), 'PERFBENCH_MARKERS': str(case.markers)}
    options = {'extra': env, 'timeout': common.HEADLINE_BATCH_TIMEOUT, 'headline_run': True, 'rss': bool(case.size)}
    setup = batch.once(engine, 'headline', skip=True, **options)
    full = batch.once(engine, 'headline', **options)
    start, end = setup['instructions'], full['instructions']
    instructions = end - start if None not in (start, end) and end > start else None
    peak = re.search(r'^PERFBENCH_RSS (\d+)$', full['output'], re.M)
    return {'wall': full['seconds'], 'instructions': instructions, 'setup_instructions': start,
            'process_instructions': end, 'peak_rss_kib': int(peak[1]) if peak else None, 'check': full['check']}


def headline_rounds(ctx, case, sample, failures=None):
    """Take one sample from each engine before moving to the next round."""
    samples = {'gnu': [], 'romacs': []}
    failures = dict(failures or {})
    for _ in range(ctx.runs):
        for engine, values in samples.items():
            if engine in failures:
                continue
            try:
                values.append(sample(engine))
            except common.SESSION_FAILURES as error:
                ctx.log(f'headline {case.name} {engine}', traceback.format_exc())
                failures[engine] = str(error).splitlines()[-1][:240] if str(error) else type(error).__name__
    for engine, values in samples.items():
        if len(set(str(sample['check']) for sample in values)) > 1:
            failures.setdefault(engine, 'rounds produced different results')
    return {engine: common.headline.figures(values, failures.get(engine)) for engine, values in samples.items()}


def headline_batch(ctx, batch, case):
    if not case.size:
        key = 'lisp' if case.operation in ('end-of-buffer', 'key') else 'corpus'
        operation = case.operation.removeprefix('undo ')
        prior = ctx.headline_edits.get((operation, case.markers), {}) if operation != case.operation else {}
        failures = {engine: f'undo needs the preceding edit, which failed: {figures["failed"]}'
                    for engine, figures in prior.items() if figures.get('failed', '').startswith('timed out')}
        figures = headline_rounds(ctx, case, lambda engine: headline_batch_sample(
            batch, engine, case, ctx.headline[key]), failures)
        if operation in ('keep-lines', 'flush-lines') and operation == case.operation:
            ctx.headline_edits[operation, case.markers] = figures
        return figures
    with tempfile.TemporaryDirectory(prefix='headline-save-', dir=ctx.work) as directory:
        path = Path(directory) / 'large.txt'
        first = common.headline.write_large(path, ctx.headline['corpus'], case.size)

        def sample(engine):
            try:
                got = headline_batch_sample(batch, engine, case, path)
                common.headline.restore_large(path, case.size, first)
                return got
            except common.SESSION_FAILURES as error:
                # The other engine needs the original contents after a partial write.
                common.headline.write_large(path, ctx.headline['corpus'], case.size)
                raise common.Refused(f'{path}: {error}') from error

        return headline_rounds(ctx, case, sample)


def headline_row(case, runs, engines):
    operation = case.operation.removeprefix('undo ')
    notes = [('one undo after ' if case.operation != operation else '') + common.headline.NOTES[operation]]
    if operation == 'stream':
        _, chunks = common.headline.stream_steps(case)
        notes.append(f'{chunks} chunks, {common.headline.STREAM_GAP * 1000:g} ms scheduled gaps')
    for engine, figures in engines.items():
        label = common.ENGINE_NAMES[engine]
        if figures.get('failed'):
            notes.append(f'{label}: {figures["failed"]} (see logs if attempted)')
        elif figures.get('instructions') is None and 'instructions' not in figures.get('unresolved', {}):
            notes.append(f'{label}: instructions unavailable or not above setup/idle')
        if not figures.get('failed') and operation == 'save' and figures.get('peak_rss_kib') is None:
            notes.append(f'{label}: peak RSS unavailable')
    gnu, romacs = engines['gnu'], engines['romacs']
    note = common.check_note(engines, '; '.join(notes)) if not (gnu.get('failed') or romacs.get('failed')) else '; '.join(notes)
    streaming = operation in ('stream', 'stream-typing')
    return common.row(case.name, 'headline', 'chunk' if streaming else 'run', gnu, romacs, runs, note) | {
        'timing': 'task-clock-net' if operation == 'stream' else 'task-clock' if streaming else None,
        'comparable': not (gnu.get('failed') or romacs.get('failed')) and gnu.get('check') == romacs.get('check')}


def micro_env(ctx, engine, source):
    """How ENGINE loads the micro loop SOURCE, as it loads a package."""
    loaded = source.with_suffix('') if engine == 'romacs' and ctx.store else source
    return {'PERFBENCH_MICRO': str(loaded), 'PERFBENCH_N': str(MICRO_N)}


def micro_runs(ctx, batch, engine, source):
    """--runs runs of the micro loop SOURCE in ENGINE."""
    extra = micro_env(ctx, engine, source)
    if engine == 'romacs' and ctx.store:
        batch.once('romacs', 'micro', skip=True, extra=extra)
    return [batch.once(engine, 'micro', extra=extra) for _ in range(ctx.runs)]


def micro_setup(ctx, batch, engine, source):
    """The median instructions of --runs runs that only load SOURCE."""
    extra = micro_env(ctx, engine, source)
    return common.median(batch.once(engine, 'micro', skip=True, extra=extra)['instructions'] for _ in range(ctx.runs))


def micro_source(directory, body):
    """The micro file of loop BODY in DIRECTORY, named by its text."""
    text = MICRO_HEAD.replace('BODY', body)
    source = directory / f'{hashlib.sha256(text.encode()).hexdigest()[:12]}.el'
    source.write_text(text)
    return source


def neomacs_compiled(ctx, batch, source):
    """SOURCE byte-compiled by neomacs's own compiler, beside a copy of it."""
    directory = ctx.work / 'micro-neomacs'
    directory.mkdir(exist_ok=True)
    copy = directory / source.name
    shutil.copy(source, copy)
    common.run([ctx.engines['neomacs'], '-Q', '--batch', '--eval', '(setq byte-compile-warnings nil)',
                '-f', 'batch-byte-compile', str(copy)], batch.env['neomacs'], directory, 300, memory=ctx.memory.get('neomacs'))
    return copy.with_suffix('.elc')


def micro_rows(ctx, batch, wanted):
    """The WANTED call-path and primitive rows: per iteration, beyond the
    empty loop, compiled in every engine."""
    selected = [(name, body) for name, body in MICRO if name in wanted]
    if not selected:
        return []
    directory = ctx.cache / 'micro' / ctx.gnu_build['sha256'][:12]  # bytecode is the engine's own
    directory.mkdir(parents=True, exist_ok=True)
    samples = {}
    for name, body in [('loop', MICRO_LOOP), *selected]:
        source = micro_source(directory, body)
        if not source.with_suffix('.elc').exists():
            common.run([ctx.engines['gnu'], '-Q', '--batch', '--eval', '(setq byte-compile-warnings nil)',
                        '-f', 'batch-byte-compile', str(source)], batch.env['gnu'], directory, 300)
        compiled = {'gnu': lambda s=source: s.with_suffix('.elc'), 'romacs': lambda s=source: s,
                    'neomacs': lambda s=source: neomacs_compiled(ctx, batch, s)}
        samples[name] = {e: ctx.attempt(e, lambda e=e: micro_runs(ctx, batch, e, compiled[e]())) for e in ctx.compared}

    def per_iteration(name, engine, key):
        return (common.median(s[key] for s in samples[name][engine])
                - common.median(s[key] for s in samples['loop'][engine])) / MICRO_N

    def figures(name, engine):
        failed = next((samples[n][engine] for n in ('loop', name) if isinstance(samples[n][engine], dict)), None)
        return failed or {'instructions': per_iteration(name, engine, 'instructions'),
                          'wall': per_iteration(name, engine, 'seconds'), 'check': None}
    rows = []
    for name, body in selected:
        engines = {engine: figures(name, engine) for engine in ctx.compared}
        rows.append(common.with_neomacs(common.row(name, 'micro', 'iteration', engines['gnu'], engines['romacs'], ctx.runs,
                                                   f'{body}; GNU compiled; {ctx.romacs_note(samples[name]["romacs"])}'), engines))
    return rows


def uncompiled_rows(ctx, batch, wanted):
    """Each WANTED UNCOMPILED row, per whole iteration less a run that only
    loads the file, GNU from source in its interpreter."""
    directory = ctx.cache / 'uncompiled'
    directory.mkdir(parents=True, exist_ok=True)
    rows = []
    for name, body in UNCOMPILED:
        if name not in wanted:
            continue
        source = micro_source(directory, body)
        loaded = {'gnu': source, 'romacs': source, 'neomacs': source}
        samples = {engine: ctx.attempt(engine, lambda e=engine: (micro_runs(ctx, batch, e, loaded[e]),
                                                                 micro_setup(ctx, batch, e, loaded[e])))
                   for engine in ctx.compared}

        def figures(engine):
            taken = samples[engine]
            if isinstance(taken, dict):
                return taken
            runs, setup = taken
            return {'instructions': (common.median(s['instructions'] for s in runs) - setup) / MICRO_N,
                    'wall': common.median(s['seconds'] for s in runs) / MICRO_N, 'check': None}
        engines = {engine: figures(engine) for engine in ctx.compared}
        rows.append(common.with_neomacs(common.row(name, 'micro', 'iteration', engines['gnu'], engines['romacs'], ctx.runs,
                                                   f'{body}; GNU interpreted; less a run that only loads it; '
                                                   f'{ctx.romacs_note(samples["romacs"][0])}'), engines))
    return rows


def elb_tarball(cache):
    """The pinned elisp-benchmarks tarball, fetched once, checked every run."""
    version, url, digest, _ = common.ELB
    path = cache / 'elb' / f'elisp-benchmarks-{version}.tar'
    if not path.exists():
        path.parent.mkdir(parents=True, exist_ok=True)
        staging_path = path.with_suffix('.part')
        with urllib.request.urlopen(url, timeout=60) as response:
            staging_path.write_bytes(response.read())
        staging_path.rename(path)
    if hashlib.sha256(path.read_bytes()).hexdigest() != digest:
        raise SystemExit(f'{path} does not match its pinned SHA-256')
    return path


def gnu_native_comp(ctx, batch):
    output, _, _ = common.run([ctx.engines['gnu'], '-Q', '--batch', '--eval',
                               '(princ (if (and (fboundp (quote native-comp-available-p)) (native-comp-available-p))'
                               ' "native-comp yes" "native-comp no"))'], batch.env['gnu'], ctx.work, 60)
    return 'native-comp yes' in output


def elb_package(ctx, column, tarball):
    """COLUMN's copy of the suite, kept between runs beside its compiled files."""
    version, count = common.ELB[0], common.ELB[3]
    root = ctx.cache / 'elb' / ctx.gnu_build['sha256'][:12] / column
    package = root / f'elisp-benchmarks-{version}'
    if not package.exists():
        root.mkdir(parents=True, exist_ok=True)
        subprocess.run(['tar', '-xf', str(tarball), '-C', str(root)], check=True, timeout=60)
    found = len(list((package / 'benchmarks').glob('*.el')))
    if found != count:
        raise common.Refused(f'elisp-benchmarks {version} has {found} member files, not {count}')
    return root, package


def elb_column(batch, engine, env, runs):
    """ENGINE's suite loaded as ENV says: its entry names and its setup-only
    runs' instructions; or why it refused."""
    try:
        entries = batch.once(engine, 'elb-prepare', extra=env)['check']
        setup = common.median(batch.once(engine, 'elb', skip=True, extra=env)['instructions'] for _ in range(runs))
    except common.Refused as error:
        return {'engine': engine, 'env': env, 'entries': [], 'failed': f'refused: {error}'}
    return {'engine': engine, 'env': env, 'entries': entries, 'setup': setup}


def elb_samples(ctx, batch, column, member):
    """--runs runs of MEMBER in COLUMN, each with the errors it reported."""
    if column.get('failed'):
        return column['failed']
    if member not in column['entries']:
        return f'no elb-{member}-entry after loading the suite'
    extra = {**column['env'], 'PERFBENCH_ELB_ENTRY': member}
    samples = []
    for _ in range(ctx.runs):
        try:
            sample = batch.once(column['engine'], 'elb', extra=extra)
        except common.Refused as error:
            return f'refused: {error}'
        errors = common.ELB_ERROR.findall(sample['output'])
        if errors:
            batch.ctx.log(f'elb {column["engine"]} {column["env"]["PERFBENCH_ELB_MODE"]} {member}', sample['output'])
        samples.append({**sample, 'errors': errors})
    return samples


def elb_rows(ctx, batch, members=None):
    """GNU ELPA's elisp-benchmarks, MEMBERS of it (None: every entry point the
    suite defines in either engine)."""
    tarball = elb_tarball(ctx.cache)
    ctx.elb_native = gnu_native_comp(ctx, batch)
    columns = [c for c in common.ELB_COLUMNS if c[1] in ctx.engines and (c[0] != 'gnu_native' or ctx.elb_native)]
    prepared = {}
    for column, engine, mode in columns:
        root, package = elb_package(ctx, column, tarball)
        if mode == 'store' and not ctx.store:
            mode = 'source'
        if mode == 'store':  # the .elc an installed package has beside each file
            gnu = elb_package(ctx, 'gnu', tarball)[1]
            for compiled in gnu.rglob('*.elc'):
                if not (package / compiled.relative_to(gnu)).exists():
                    shutil.copy(compiled, package / compiled.relative_to(gnu))
        env = {'PERFBENCH_ELB_DIR': str(package), 'PERFBENCH_ELB_MODE': mode, 'PERFBENCH_ELN': str(root / 'eln')}
        prepared[column] = elb_column(batch, engine, env, ctx.runs)
    found = sorted({e for p in prepared.values() for e in p['entries']})
    if not found:
        raise common.Refused('; '.join(f'{common.ENGINE_NAMES[c]}: {p["failed"]}' for c, p in prepared.items()))
    rows = []
    for member in found if members is None else sorted(members):
        watch = common.LoadWatch()
        samples = watch.during(lambda m=member: {c: elb_samples(ctx, batch, prepared[c], m) for c in prepared})
        engines = {c: common.elb_member(samples[c], prepared[c].get('setup')) for c in prepared}
        ran = samples['romacs'] if isinstance(samples['romacs'], list) else None
        made = common.row(f'elb {member}', 'elb', 'run', engines['gnu'], engines['romacs'], ctx.runs,
                          '; '.join(filter(None, [common.elb_note(engines), ran and ctx.romacs_note(ran)])))
        made.update({c: engines[c] for c in ('gnu_native', 'neomacs') if c in engines})
        made['load'] = watch.peak
        rows.append(made)
    summaries = [common.elb_geomean_row(rows, list(prepared), ctx.runs),
                 common.elb_median_row(rows, ctx.runs)] if members is None else []
    return rows + summaries


__all__ = [
    'BATCH', 'Batch', 'MICRO', 'MICRO_HEAD', 'MICRO_LOOP', 'MICRO_N', 'SYNTAX_FILES',
    'SYNTAX_LEFT_OUT', 'SYNTAX_OPS', 'UNCOMPILED', 'elb_column', 'elb_package', 'elb_rows',
    'elb_samples', 'elb_tarball', 'gnu_native_comp', 'headline_batch', 'headline_batch_sample',
    'headline_rounds', 'headline_row', 'micro_env', 'micro_rows', 'micro_runs', 'micro_setup',
    'micro_source', 'neomacs_compiled', 'syntax_row', 'syntax_rows', 'uncompiled_rows',
]
