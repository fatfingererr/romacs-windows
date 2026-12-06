#!/usr/bin/env python3
"""Standing benchmark suite: Romacs against pinned GNU Emacs, row by row.

Each row runs one workload in pinned GNU Emacs ($ROMACS_GNU_ORACLE, or --gnu)
and in one Romacs build, each engine in private HOME/XDG/TMPDIR trees, on the
same pinned inputs.  Results go to OUT/<commit>/<UTC time>/ as results.json
and table.md; the table is printed.

Rows are picked by area or name: `--only syntax,typing' or `--only "key
self-insert text"'; a name may be a glob (`--only "*c-ts-mode"').  `--list'
prints every row and its areas.  Without --only, perfbench omits opt-in areas
(`headline', `mail') and runs only the default members of elisp-benchmarks.

Fast dev-loop and campaign options:
  --quick            curated ~11-row fast cross-section (< 60s), defaults
                     --runs 1 unless --runs is given (also selects a 1,000-msg
                     Maildir under `--only mail --quick').
  --only elisp       all `lisp' micro/prims/uncompiled rows + every member of
                     GNU ELPA `elisp-benchmarks'.
  --only mail        `romacs-mail' vs `notmuch' + loopback SMTP send UI block.
  --reuse-runtime    reuse an existing compiled `.lisp' store beside --romacs
                     instead of staging and running `--compile-lisp-tree'.
  --baseline PATH    diff Romacs `instr' and `wall' against a prior
                     results.json (or run dir) with a Campaign delta summary.
"""
import argparse
import fnmatch
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import traceback
import types

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))

import batch  # noqa: E402
import common  # noqa: E402
import gui  # noqa: E402
import mail  # noqa: E402
import report  # noqa: E402
import staging  # noqa: E402

# Curated fast cross-section (~11 rows across startup, syntax, font-lock, lisp,
# elb, search, completion, and open) targeting < 60s under `--quick'.
QUICK_ROWS = (
    'startup -Q --batch',
    'occur xdisp.c',
    'font-lock-ensure ORG-NEWS',
    'syntax-ppss subr.el emacs-lisp-mode',
    'syntax-ppss fileio.c c-ts-mode',
    'font-lock-ensure fileio.c c-ts-mode',
    'micro named call',
    'prim gethash',
    'elb smie',
    'C-x C-f 5000 files fido',
    'open xdisp.c c-ts-mode',
)
QUICK_SET = frozenset(QUICK_ROWS)
OPT_IN_AREAS = frozenset({'headline', 'mail'})


def catalogue():
    """(row, areas) of every row, in table order; the elb area's members
    beyond ELB_DEFAULT are found by loading the suite, so they are not here."""
    rows = [(name, areas) for name, _, areas in batch.BATCH]
    rows += [(name, areas) for name, *_, areas, _ in batch.syntax_rows()]
    rows += [(name, ('lisp', 'elisp')) for name, _ in batch.MICRO + batch.UNCOMPILED]
    rows += [(f'elb {member}', ('lisp', 'elisp', 'elb')) for member in common.ELB_DEFAULT]
    rows += gui.LAUNCH + [(name, ('typing',) if 'self-insert' in name else ('typing', 'motion'))
                          for name in gui.TEXT_KEYS]
    rows += [(name, areas) for name, *_, areas in gui.CODE_KEYS]
    rows += [(name, areas) for name, *_, areas in gui.COMPLETIONS]
    rows += [(name, areas) for name, *_, areas in gui.SESSION_SHIPPED]
    rows += [(name, ('mail',)) for name, _ in mail.MAIL_ROWS]
    rows += [(case.name, ('headline',)) for case in common.headline.ROWS]
    return [(name, (*areas, 'quick') if name in QUICK_SET and 'quick' not in areas else areas)
            for name, areas in rows]


def selection(only, rows):
    """The rows ONLY (a list of comma-separated areas, row names and globs)
    selects from ROWS, catalogue()'s, and whether it asks for every elb
    member.  None omits opt-in areas (headline, mail).  An unknown word stops
    the run."""
    if not only:
        return [name for name, areas in rows if not (OPT_IN_AREAS & set(areas))], False
    words = [word.strip() for item in only for word in item.split(',') if word.strip()]
    areas = {area for _, row_areas in rows for area in row_areas} | {'elb', 'elisp', 'quick', 'mail'}
    unknown = [w for w in words if w not in areas and not any(fnmatch.fnmatchcase(name, w) for name, _ in rows)
               and not w.startswith('elb ')]
    if unknown:
        raise SystemExit(f'--only: nothing is called {unknown}; areas: {", ".join(sorted(areas))} (--list names the rows)')
    chosen = [name for name, row_areas in rows
              if any(w in row_areas or fnmatch.fnmatchcase(name, w) for w in words)]
    members = [w for w in words if w.startswith('elb ') and w not in chosen and not any(c in w for c in '*?[')]
    every_member = 'elb' in words or 'elisp' in words
    return chosen + members, every_member


def format_list(rows=None):
    """Render `--list' output naming every row, its areas, and campaign aliases."""
    rows = catalogue() if rows is None else rows
    lines = [f'{name:48} {" ".join(areas)}' for name, areas in rows]
    lines += [
        f'{"elb MEMBER":48} elb elisp (every member: --only elb or --only elisp)',
        '',
        'Campaign & opt-in areas: quick (fast cross-section, --quick), elisp (all lisp + all elb), '
        'mail (romacs-mail vs notmuch + SMTP), headline, elb.',
    ]
    return '\n'.join(lines)


class Context:
    def __init__(self, args, run_dir, cache, fixtures_dir, runtime, romacs, store):
        """STORE: the compiled store ROMACS loads from; None for --romacs-source."""
        self.args, self.run_dir, self.cache, self.fixtures, self.store = args, run_dir, cache, fixtures_dir, store
        self.runs, self.tools = args.runs, args.tools
        self.engines = {'gnu': args.gnu, 'romacs': str(romacs)}
        self.gnu_build = common.gnu_build(args.gnu)
        if args.neomacs:
            self.engines['neomacs'] = str(Path(args.neomacs).expanduser())
        self.compared = tuple(self.engines)
        self.memory = {'neomacs': common.NEOMACS_MEMORY}
        self.engine_env = {
            'gnu': {},
            'neomacs': {},
            'romacs': {
                'ROMACS_RUNTIME_ROOT': str(runtime),
                'ROMACS_LISP_DIR': str(runtime / 'lisp'),
                'ROMACS_COMPILED_LISP': 'on' if store else 'off',
                'ROMACS_GNU_SOURCE': os.environ.get('ROMACS_GNU_SOURCE', ''),
            },
        }
        # Private trees hold compositor sockets, which take 108 bytes at most.
        (cache.parent / 'w').mkdir(exist_ok=True)
        self.work = Path(tempfile.mkdtemp(dir=cache.parent / 'w'))
        if len(str(self.work)) > 75:  # + /romacs-XXXXXXXX/wayland-NN
            raise SystemExit(f'{self.work}: too long for socket paths; give a shorter --out')
        self.engine_env['romacs'].update(entry.split('=', 1) for entry in args.romacs_env)
        self.engine_env = {name: self.engine_env[name] for name in self.engines}
        self.grammars, self.grammar_commits = staging.c_grammar(cache)
        if self.grammars and 'gnu' in self.engine_env:
            self.engine_env['gnu']['PERFBENCH_GRAMMARS'] = str(self.grammars)
        self.skipped = []
        self.elb_native = None
        self.header_bytes = None
        self.history_commits = None
        self.headline_edits = {}

    def attempt(self, engine, function):
        """FUNCTION's result; neomacs, which a row need not have, says why it
        has none.  GNU's and Romacs's failures are the row's."""
        try:
            return function()
        except common.SESSION_FAILURES as error:
            if engine != 'neomacs':
                raise
            self.log(f'neomacs {time.monotonic_ns()}', traceback.format_exc())
            return {'instructions': None, 'wall': None, 'failed': f'not run: {str(error)[:160]}'}

    def store_marks(self):
        return common.store_marks(self.store) if self.store else {}

    def store_since(self, marks):
        return common.store_since(self.store, marks) if self.store else {'compiled': set(), 'published': 0}

    def romacs_note(self, samples):
        return common.store_note(samples) if self.store else 'Romacs: source'

    def scratch(self, suffix):
        """A fresh path in the work directory."""
        return self.work / f'{time.monotonic_ns()}{suffix}'

    def log(self, name, text):
        logs = self.run_dir / 'logs'
        logs.mkdir(exist_ok=True)
        (logs / (re.sub(r'[^A-Za-z0-9_.-]', '-', name) + '.log')).write_text(text)


def plan(ctx, wanted, every_member):
    """(rows of one runner, the runner) for every runner with a row WANTED."""
    batch_runner = None

    def batch_():
        nonlocal batch_runner
        batch_runner = batch_runner or batch.Batch(ctx)
        return batch_runner

    inputs = lambda: gui.session_inputs(ctx, wanted)  # noqa: E731
    ordered = [n for n, _ in catalogue()]
    steps = [([name], lambda n=name, w=workload: [batch_().workload(n, w)]) for name, workload, _ in batch.BATCH]
    steps += [([name], lambda n=name, p=path, m=mode, o=op, w=what: [batch.syntax_row(batch_(), n, p, m, o, w)])
              for name, _, path, mode, op, _, what in batch.syntax_rows()]
    steps += [
        ([n for n, _ in batch.MICRO], lambda: batch.micro_rows(ctx, batch_(), wanted)),
        ([n for n, _ in batch.UNCOMPILED], lambda: batch.uncompiled_rows(ctx, batch_(), wanted)),
        (sorted({f'elb {m}' for m in common.ELB_DEFAULT} | {w for w in wanted if w.startswith('elb ')}),
         lambda: batch.elb_rows(ctx, batch_(), None if every_member else
                                {w.removeprefix('elb ') for w in wanted if w.startswith('elb ')})),
        ([n for n, _ in gui.LAUNCH], lambda: gui.launch_rows(ctx, wanted)),
        ([n for n in ordered if n in gui.TEXT_KEYS or n in {c[0] for c in gui.CODE_KEYS + gui.COMPLETIONS}],
         lambda: gui.key_rows(ctx, wanted, inputs(), ordered)),
        ([n for n, *_ in gui.SESSION_SHIPPED], lambda: gui.session_rows(ctx, wanted, inputs())),
        ([n for n, _ in mail.MAIL_ROWS], lambda: mail.mail_rows(ctx, wanted)),
    ]
    steps += [([case.name], lambda case=case: [gui.run_headline(ctx, batch_, case)]) for case in common.headline.ROWS]
    return [(names, function) for names, function in steps if any(n in wanted for n in names)]


def build_parser():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--romacs')
    parser.add_argument('--gnu', default=os.environ.get('ROMACS_GNU_ORACLE'),
                        help='the GNU engine (default: $ROMACS_GNU_ORACLE, the pinned oracle)')
    parser.add_argument('--runtime')
    parser.add_argument('--commit')
    parser.add_argument('--romacs-profile', help='build profile when the binary does not carry it')
    parser.add_argument('--runs', type=int, default=None, help='runs per row (default: 1 with --quick, else 3)')
    parser.add_argument('--quick', action='store_true',
                        help='fast dev-loop preset: defaults --runs 1 and selects the quick cross-section if --only is omitted')
    parser.add_argument('--only', nargs='+', help='areas, row names or globs, comma or space separated')
    parser.add_argument('--list', action='store_true', help='print every row and its areas, and exit')
    parser.add_argument('--max-load', type=float, default=8.0)
    parser.add_argument('--out', default=os.environ.get('ROMACS_PERFBENCH_OUT', '~/.cache/romacs/perf-bench'))
    parser.add_argument('--previous', help='results.json to compare with (default: the newest saved run)')
    parser.add_argument('--baseline', help='explicit baseline results.json or run dir for campaign delta summary')
    parser.add_argument('--reuse-runtime', action='store_true',
                        help='reuse an existing compiled .lisp store beside --romacs instead of staging')
    parser.add_argument('--romacs-mail', help='path to romacs-mail binary for --only mail')
    parser.add_argument('--tools', default=common.parity_live.TOOLS)
    parser.add_argument('--keep', action='store_true', help='keep the private trees')
    parser.add_argument('--neomacs', help='add neomacs as a third engine, as this program installs')
    parser.add_argument('--neomacs-commit', help='the commit --neomacs was built from, recorded with its build')
    parser.add_argument('--romacs-env', action='append', default=[], metavar='KEY=VALUE',
                        help="add to Romacs's environment; ROMACS_USAGE_LOG=FILE also puts each counted act on that log")
    parser.add_argument('--romacs-source', action='store_true',
                        help='measure Romacs from source, with no compiled store or world, not as an installation runs')
    return parser


def parse_args(argv=None):
    """Parse CLI arguments and resolve --quick defaults for --runs and --only."""
    args = build_parser().parse_args(argv)
    if args.runs is None:
        args.runs = 1 if args.quick else 3
    if args.quick and not args.only:
        args.only = ['quick']
    if args.baseline and args.previous:
        raise SystemExit('--baseline and --previous cannot both be given')
    return args


def _run_steps(ctx, wanted, every_member, pins):
    """Execute planned runners, recording timings and skipped failures."""
    rows, timings = [], []
    if any(case.name in wanted for case in common.headline.ROWS):
        try:
            staging.prepare_headline(ctx, pins, wanted)
        except ValueError as error:
            raise SystemExit(str(error)) from error
    for names, function in plan(ctx, set(wanted), every_member):
        mine = [n for n in names if n in wanted]
        label = mine[0] if len(mine) == 1 else f'{mine[0]} and {len(mine) - 1} more'
        started_at, watch = time.time(), common.LoadWatch()
        try:
            made = watch.during(function)
        except Exception as error:  # noqa: BLE001 -- one runner's failure is reported, the rest still run
            ctx.skipped.append(f'{label}: {error}')
            ctx.log(f'{label} error', traceback.format_exc())
            print(f'  {label}: not run: {error}', flush=True)
            continue
        for r in made:
            r.setdefault('load', watch.peak)
        rows += made
        timings.append([label, round(time.time() - started_at, 1)])
        print(f'  {label}: {time.time() - started_at:.0f}s, load up to {watch.peak:.1f}', flush=True)
    return rows, timings


def _resolve_previous(args, out_root, run_dir, romacs_lisp, meta):
    """Load baseline or previous runs and record metadata fields."""
    if args.baseline:
        data, target = report.load_baseline(args.baseline)
        bmeta = data.get('meta') or {}
        meta['baseline'] = str(target)
        meta['baseline_label'] = f'{(bmeta.get("commit") or "")[:12]} {bmeta.get("started") or ""}'.strip() or str(target)
        meta['previous'] = bmeta.get('started')
        return [data]
    previous = report.previous_results(out_root, args.previous, run_dir, romacs_lisp)
    meta['previous'] = previous[0]['meta']['started'] if previous else None
    return previous


def main(argv=None):
    args = parse_args(argv)
    if args.list:
        print(format_list())
        return 0
    wanted, every_member = selection(args.only, catalogue())
    if not args.romacs or not args.gnu:
        raise SystemExit('needs --romacs, and --gnu or $ROMACS_GNU_ORACLE')
    if not os.environ.get('ROMACS_GNU_SOURCE'):
        raise SystemExit('needs ROMACS_GNU_SOURCE, the Emacs tree the fixtures come from')
    os.environ.pop('LD_LIBRARY_PATH', None)  # a toolchain's would break an installed engine
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    args.romacs = str(Path(args.romacs).expanduser().resolve())
    runtime, commit = staging.runtime_of(args), staging.commit_of(args)
    common.parity_live.GNU = args.gnu
    out_root = Path(args.out).expanduser().resolve()
    cache = out_root / 'cache'
    cache.mkdir(parents=True, exist_ok=True)
    romacs, runtime, store, install = staging.resolve_romacs_runtime(
        cache, args.romacs, runtime, romacs_source=args.romacs_source, reuse_runtime=args.reuse_runtime)
    os.environ.update(ROMACS_RUNTIME_ROOT=str(runtime), ROMACS_LISP_DIR=str(runtime / 'lisp'),
                      ROMACS_COMPILED_LISP='on' if store else 'off')
    started = time.strftime('%Y%m%dT%H%M%SZ', time.gmtime())
    run_dir = out_root / commit[:12] / started
    run_dir.mkdir(parents=True)
    fixtures_dir, pins = staging.fixtures(cache, os.environ['ROMACS_GNU_SOURCE'])
    ctx = Context(args, run_dir, cache, fixtures_dir, runtime, romacs, store)
    meta = {
        'commit': commit, 'started': started, 'romacs': str(Path(args.romacs).resolve()),
        'romacs_lisp': 'compiled store' if store else 'source', 'install': install,
        'neomacs': common.neomacs_build(args) if args.neomacs else None,
        'romacs_sha256': hashlib.sha256(Path(args.romacs).read_bytes()).hexdigest(), 'runtime': str(runtime),
        'gnu': args.gnu, 'gnu_build': ctx.gnu_build, 'runs': args.runs, 'only': args.only, 'quick': args.quick,
        'reuse_runtime': args.reuse_runtime, 'max_load': args.max_load, 'load_start': common.load(),
        'fixtures': pins, 'cpus': os.cpu_count(), 'c_grammar': staging.grammar_versions(ctx),
    }
    meta['romacs_profile'] = staging.profile_of(args.romacs, meta['romacs_sha256'], args.romacs_profile)
    print(f'perfbench {commit[:12]} -> {run_dir}; load {meta["load_start"]:.1f}', flush=True)
    began = time.time()
    try:
        rows, timings = _run_steps(ctx, wanted, every_member, pins)
    finally:
        if not args.keep:
            shutil.rmtree(ctx.work, ignore_errors=True)
    meta['seconds'], meta['timings'] = round(time.time() - began), timings
    meta['load_end'] = common.load()
    meta['elb_native'] = ctx.elb_native
    meta['header_bytes'] = ctx.header_bytes
    meta['history_commits'] = ctx.history_commits
    meta['history_commit'] = common.UPSTREAM
    previous = _resolve_previous(args, out_root, run_dir, meta['romacs_lisp'], meta)
    results = {'meta': meta, 'skipped': ctx.skipped,
               'rows': report.with_ratios(report.gate_walls(rows, args.max_load), previous)}
    (run_dir / 'results.json').write_text(json.dumps(results, indent=1) + '\n')
    text = report.table(results)
    (run_dir / 'table.md').write_text(text)
    print(text)
    return 0


# Backward-compatible re-exports + live monkeypatch forwarding to owning modules.
_OWNERS = {}
for _mod in (common, staging, batch, gui, mail, report):
    for _name in getattr(_mod, '__all__', ()):
        globals()[_name] = getattr(_mod, _name)
        _OWNERS[_name] = _mod


class _PerfbenchModule(types.ModuleType):
    def __setattr__(self, name, value):
        super().__setattr__(name, value)
        owner = _OWNERS.get(name)
        if owner is not None:
            setattr(owner, name, value)


sys.modules[__name__].__class__ = _PerfbenchModule

if __name__ == '__main__':
    sys.exit(main())
