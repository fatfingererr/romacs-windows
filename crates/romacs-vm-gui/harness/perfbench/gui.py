"""GUI workloads: launch, per-key typing/scroll/motion/completion, session rows, and headline GUI."""
from contextlib import ExitStack
import os
from pathlib import Path
import shutil
import signal
import statistics
import subprocess
import time
import traceback

import batch
import common

SESSION_METRICS = ('wall', 'block', 'instructions', 'first', 'key', 'keys', 'cores')
LAUNCH_PERIOD = 1_000_000
GL_ENGINES = frozenset({'romacs', 'neomacs'})
LAUNCH = [('launch to first paint', ('startup',)), ('launch to idle', ('startup',))]
TEXT_KEYS = {
    'key self-insert text': ['a'],
    'key C-f text': ['-M', 'ctrl', 'f', '-m', 'ctrl'],
    'key C-n text': ['-M', 'ctrl', 'n', '-m', 'ctrl'],
}
CTRL = lambda keys: ['-M', 'ctrl', *[a for k in keys for a in ('-k', k)], '-m', 'ctrl']  # noqa: E731
ALT = lambda key: ['-M', 'alt', '-k', key, '-m', 'alt']  # noqa: E731
CODE_KEYS = [
    ('key self-insert xdisp.c c-ts-mode', 'src/xdisp.c', True, 'middle', (['x'],), .15,
     ('typing', 'font-lock', 'c-ts-mode', 'xdisp.c')),
    ('key self-insert subr.el emacs-lisp-mode', 'lisp/subr.el', False, 'middle', (['x'],), .15,
     ('typing', 'font-lock', 'emacs-lisp-mode', 'subr.el')),
    ('scroll C-v xdisp.c c-ts-mode', 'src/xdisp.c', True, 'top', (CTRL(['v']),), .2,
     ('scroll', 'motion', 'font-lock', 'c-ts-mode', 'xdisp.c')),
    ('scroll C-v subr.el emacs-lisp-mode', 'lisp/subr.el', False, 'top', (CTRL(['v']),), .2,
     ('scroll', 'motion', 'font-lock', 'emacs-lisp-mode', 'subr.el')),
    ('jump goto-line forward xdisp.c c-ts-mode', 'src/xdisp.c', True, 'top', (['-k', 'F6'],), .3,
     ('motion', 'font-lock', 'c-ts-mode', 'xdisp.c')),
    ('jump goto-line back xdisp.c c-ts-mode', 'src/xdisp.c', True, 'bottom', (['-k', 'F7'],), .3,
     ('motion', 'font-lock', 'c-ts-mode', 'xdisp.c')),
    ('jump M-> and M-< xdisp.c c-ts-mode', 'src/xdisp.c', True, 'top', (ALT('greater'), ALT('less')), .3,
     ('motion', 'font-lock', 'c-ts-mode', 'xdisp.c')),
]
KEYSYM = {'-': 'minus'}
COMPLETIONS = [
    ('C-x C-f 5000 files fido', CTRL(['x', 'f']), 'file-1', 'fido', ('find-file', 'completion')),
    ('M-x fido', ['-M', 'alt', 'x', '-m', 'alt'], 'find-fi', 'fido', ('completion',)),
    ('C-x C-f 5000 files romacs-complete', CTRL(['x', 'f']), 'file-1', 'layer', ('find-file', 'completion')),
]
KEYS_PER_ROUND = 20
SESSION_SHIPPED = [
    ('open xdisp.c c-ts-mode', 'open-xdisp-ts', None, 120, ('find-file', 'font-lock', 'c-ts-mode', 'xdisp.c')),
    ('open 15 MB header c-ts-mode', 'open-header-ts', None, 300, ('find-file', 'c-ts-mode')),
    ('vc-print-root-log whole history', 'vc-history', 1, 300, ('vc',)),
    ('theme switch first visit', 'theme-first', None, 120, ('theme',)),
    ('theme switch cycled', 'theme-cycle', None, 120, ('theme',)),
]
GNU_THEMES = (['modus-operandi', 'modus-vivendi', 'tango-dark'],
              ['wombat', 'leuven', 'adwaita', 'deeper-blue', 'misterioso'])
SESSION_THEMES = {
    'gnu': GNU_THEMES,
    'neomacs': GNU_THEMES,
    'romacs': (['dracula', 'nord', 'gruvbox-dark'],
               ['zenburn', 'solarized-dark', 'tokyonight-night', 'monokai-classic', 'catppuccin-mocha']),
}
HEADER_LINES = 146_000  # about 15 MB, the shape of a generated register header
FIDO = '(fido-vertical-mode 1)'
LAYER = ("(progn (custom-reevaluate-setting 'completion-styles)"
         " (custom-reevaluate-setting 'completion-category-overrides) (romacs-complete-mode 1))")
QUIET = '(setq auto-save-default nil create-lockfiles nil make-backup-files nil) (blink-cursor-mode -1)'
RECOVER = '(progn (delete-other-windows) (switch-to-buffer "*scratch*") t)'
TEXT = ''.join(f'line {i} of some ordinary prose text, about sixty bytes long\n' for i in range(200))


def gui_init(engine, idle_file=None, shipped=False):
    """The GUI init: GNU's --loadup settings (Romacs's own defaults off in
    Romacs, unless SHIPPED), the probe and perfbench-gui.el."""
    idle = ('(add-hook (quote emacs-startup-hook) (lambda () (run-with-idle-timer 0 nil'
            f' (lambda () (perfbench-gui-write-loaded {common.parity_live.lisp_string(str(idle_file) + "-loaded")})'
            f' (perfbench-gui-stamp {common.parity_live.lisp_string(str(idle_file))}) (kill-emacs 0)))))\n'
            if idle_file else '')
    return (';; -*- lexical-binding: t -*-\n'
            f'(load {common.parity_live.lisp_string(str(common.GUI_LISP))} nil t)\n'
            + (('' if shipped else common.real_init.GNU_COMPLETION_UI + common.parity_live.ROMACS_DEFAULTS_OFF)
               if engine == 'romacs' else common.real_init.gnu_settings())
            + '(setq inhibit-startup-screen t)\n' + idle
            + f'(load {common.parity_live.lisp_string(str(common.parity_live.PROBE))} nil t)\n'
            '(perfbench-gui-stamp (expand-file-name "alive" parity-probe-dir))\n')


def fresh_session_dirs(root):
    """Move the last launch's compositor and probe directories aside."""
    for name in ('labwc', 'probe'):
        if (root / name).exists():
            (root / name).rename(root / f'{name}-{time.time_ns()}')
    (root / 'probe').mkdir()


def recorded(argv, stat, data=None):
    """ARGV under `perf stat', and with DATA within `perf record -c'."""
    counted = ['perf', 'stat', '-x,', '-e', 'instructions:u', '-o', str(stat), '--', *argv]
    if data is None:
        return counted
    return ['perf', 'record', '-q', '-N', '-B', '-e', 'instructions:u', '-c', str(LAUNCH_PERIOD), '-o', str(data),
            '--', *counted]


def recorded_instructions(stat, data=None):
    """A `recorded' run's instructions:u: with DATA, every thread but llvmpipe's."""
    if data is None:
        return common.stat_instructions(stat.read_text())

    def perf(*args):
        return subprocess.run(['perf', *args, '-i', str(data)], check=True, capture_output=True, text=True,
                              errors='replace', timeout=120).stdout
    return common.less_llvmpipe(common.stat_instructions(stat.read_text()), perf('script', '-F', 'comm,period'),
                                perf('report', '--stats'))


def launch_samples(ctx, engine):
    """ENGINE's warm launches, --runs of them after one that warms the page cache."""
    root, home, env = common.parity_live.private_tree(engine, ctx.work, ctx.tools)
    env.update(ctx.engine_env[engine])
    idle_file = root / 'idle'
    init = gui_init(engine, idle_file)
    if engine == 'romacs':
        (home / '.config/romacs').mkdir()
        (home / '.config/romacs/init.el').write_text(init)
        env.update(ROMACS_GUI_FONT='Iosevka', ROMACS_GUI_FONT_SIZE='14')
        common.parity_live.prepare_world(ctx.engines['romacs'], env, root / 'work')
        argv = [ctx.engines['romacs'], '--loadup', '--trace-latency']
    else:
        (root / 'init.el').write_text(init)
        argv = [ctx.engines[engine], '-Q', '--font', 'Iosevka-14', '-l', str(root / 'init.el')]
    samples = []
    for n in range(ctx.runs + 1):  # the first launch warms the page cache
        fresh_session_dirs(root)
        if idle_file.exists():
            idle_file.unlink()
        stat = root / f'launch-{n}.stat'
        data = root / f'launch-{n}.data' if engine in GL_ENGINES else None
        marks = ctx.store_marks()
        launcher = common.parity_live.Engine(engine, recorded(argv, stat, data), root, None, dict(env), 120)
        try:
            launcher.start(ctx.tools)
            spawned = float((root / 'probe/alive').read_text()) - launcher.startup_seconds
            common.parity_live.wait(idle_file.exists, 120, f'{engine} idle', launcher.process)
            launcher.process.wait(timeout=30)
        finally:
            launcher.stop()
        paint = common.first_paint((root / 'engine.log').read_text(errors='replace'))
        samples.append({'idle': float(idle_file.read_text()) - spawned,
                        'paint': paint,
                        'instructions': recorded_instructions(stat, data),
                        'loaded': common.parity_live.read_sexp(Path(f'{idle_file}-loaded').read_text()),
                        **ctx.store_since(marks)})
    return samples[1:]


def launch_rows(ctx, wanted):
    """Warm launches of each engine: to Romacs's first paint and to idle."""
    engines = ctx.compared if 'launch to idle' in wanted else ('romacs',)
    launches = {engine: ctx.attempt(engine, lambda e=engine: launch_samples(ctx, e)) for engine in engines}
    figures = {e: launches[e] if isinstance(launches[e], dict) else
               {'instructions': common.median(s['instructions'] for s in launches[e]),
                'wall': common.median(s['idle'] for s in launches[e]), 'check': None} for e in engines}
    rows = []
    if 'launch to first paint' in wanted:
        rows.append(common.row('launch to first paint', 'gui', 'run', None,
                               {'instructions': None, 'wall': common.median(s['paint'] for s in launches['romacs'])},
                               ctx.runs,
                               'Romacs only (its --trace-latency first-paint); GNU has no paint mark; '
                               + ctx.romacs_note(launches['romacs'])))
    if 'launch to idle' in wanted:
        rows.append(common.with_neomacs(common.row(
            'launch to idle', 'gui', 'run', figures['gnu'], figures['romacs'], ctx.runs,
            'spawn to the first idle after emacs-startup-hook; instructions to exit there, '
            "every thread but llvmpipe's: GNU's exact under perf stat alone, a GL "
            "engine's that less llvmpipe's samples under perf record, erring high as its "
            'wall does; ' + ctx.romacs_note(launches['romacs'])), figures))
    return rows


def generated_header(lines):
    """A generated C register header of LINES lines, the same on every run."""
    def line(n):
        name = f'#define REG_{n // 12:06}_CNTL__FIELD_{n % 12:02}_MASK'
        return f'//REG_{n // 12:06}_CNTL\n' if n % 12 == 0 else f'{name:<96}0x{(n * 2654435761) % 2 ** 32:08X}L\n'
    return ''.join(line(n) for n in range(lines))


def session_inputs(ctx, wanted):
    """A private clone of the pinned tree with src/xdisp.c changed, the
    generated header, and (when needed) a clone at upstream master."""
    repo = ctx.work / 'session-repo'
    if not repo.exists():
        common.git('clone', '-q', '--shared', str(ctx.fixtures / common.TREE), str(repo))
        with (repo / 'src/xdisp.c').open('a') as out:
            out.write('/* perfbench */\n')
    header = ctx.work / 'generated.h'
    if not header.exists():
        header.write_text(generated_header(HEADER_LINES))
        ctx.header_bytes = header.stat().st_size
    history = ctx.work / 'session-history'
    if 'vc-print-root-log whole history' in wanted and not history.exists():
        common.git('clone', '-q', '--shared', '--no-checkout', str(ctx.fixtures / common.TREE), str(history))
        common.git('-c', 'advice.detachedHead=false', 'checkout', '-q', common.UPSTREAM, cwd=history)
        ctx.history_commits = int(common.git('rev-list', '--count', 'HEAD', cwd=history))
    return repo, header, history


def tree_cpu(pid):
    """CPU seconds so far of process PID and its descendants, reaped children included."""
    tick = os.sysconf('SC_CLK_TCK')
    parents, ticks = {}, {}
    for entry in Path('/proc').iterdir():
        if entry.name.isdigit():
            try:
                fields = (entry / 'stat').read_text().rpartition(')')[2].split()
            except OSError:
                continue
            parents[int(entry.name)] = int(fields[1])
            ticks[int(entry.name)] = sum(int(f) for f in fields[11:15])

    def within(candidate):
        while candidate in parents:
            if candidate == pid:
                return True
            candidate = parents[candidate]
        return False
    return sum(t for p, t in ticks.items() if within(p)) / tick


def parse_session_result(name, raw_text):
    """Parse perfbench-session.el's result file; raise Refused immediately on
    an unexpected prompt or error record instead of waiting out a timeout."""
    parsed = common.parity_live.read_sexp(raw_text)
    if isinstance(parsed, list) and len(parsed) >= 2 and str(parsed[0]) == ':error':
        raise common.Refused(f'{name}: {parsed[1]}')
    if not isinstance(parsed, list) or len(parsed) != 5:
        raise common.Refused(f'{name}: malformed session result: {raw_text.strip()[:120]!r}')
    return parsed


def check_minibuffer_free(session, context):
    """Fail fast with the active prompt text if an unexpected minibuffer is open."""
    prompt = session.ask('(perfbench-gui-minibuffer-prompt)', 15)
    if prompt is not None:
        raise common.Refused(f'{context}: unexpected minibuffer prompt: {prompt!r}')


def session_command(session, name, rate, rounds, timeout=120):
    """Wall, block and instructions of command NAME, the median of ROUNDS."""
    samples, checks, detail = [], [], None
    for n in range(rounds):
        done = session.root / f'work/{name}-{n}'
        session.ask(f'(perfbench-session-arm (quote {name}) {common.parity_live.lisp_string(str(done))})', 120)
        time.sleep(.5)

        def act():
            session.engine.keys(['-k', 'F5'])
            common.parity_live.wait(done.exists, timeout, f'{name} result', session.engine.process, .01)
        cpu = tree_cpu(session.engine.process.pid)
        instructions, elapsed = session.counted(act, timeout, label=name)
        cpu = tree_cpu(session.engine.process.pid) - cpu
        seconds, block, first, key, keys = parse_session_result(name, done.read_text())
        samples.append({'wall': seconds, 'block': block, 'first': first, 'key': key, 'keys': keys,
                        'cores': cpu / elapsed if elapsed else None,
                        'instructions': None if instructions is None else instructions - rate * elapsed})
        check, detail = session.ask(f'(perfbench-session-finish (quote {name}))', 120)
        checks.append(check)
        time.sleep(.5)
    return session_medians(samples, checks) | {'detail': detail}


def session_medians(samples, checks):
    """SAMPLES' medians, when every round made the same thing, or a refusal."""
    if len(set(map(str, checks))) > 1:
        raise common.Refused(f'rounds differ: {checks}')
    return {metric: common.median(s.get(metric) for s in samples) for metric in SESSION_METRICS} | {'check': checks[0]}


def session_row(session, name, function, recover):
    """FUNCTION's figures, or why it has none, the session left ready for the
    next by RECOVER."""
    if session.stopped:
        return {'wall': None, 'block': None, 'instructions': None, 'failed': f'not run: {session.stopped}'}
    print(f'    {session.engine.name} {name}', flush=True)
    try:
        return function()
    except common.SESSION_FAILURES as error:
        try:
            for _ in range(3):
                session.engine.keys(common.parity_live.C('g'))
            session.ask(recover, 15)
        except common.SESSION_FAILURES:
            session.stopped = f'the session stopped answering in {name.removeprefix("session ")}'
        return {'wall': None, 'block': None, 'instructions': None, 'failed': f'not run: {str(error)[:160]}'}


class Session:
    """One engine's GUI session on the probe, measuring key phases."""

    usage_log = False

    def __init__(self, ctx, engine, shipped=False):
        root, home, env = common.parity_live.private_tree(engine, ctx.work, ctx.tools)
        env.update(ctx.engine_env[engine])
        init = gui_init(engine, shipped=shipped)
        start = {'gnu': common.parity_live.gnu_engine,
                 'romacs': lambda *a: common.parity_live.romacs_engine(ctx.engines['romacs'], *a),
                 'neomacs': lambda *a: common.parity_live.neomacs_engine(ctx.engines.get('neomacs'), *a)}[engine]
        self.ctx, self.marks, self.stopped = ctx, ctx.store_marks(), None
        self.engine = start(root, home, env, init, None, 120, ctx.tools)
        self.root = root
        self.usage_log = engine == 'romacs' and bool(env.get('ROMACS_USAGE_LOG'))

    def romacs_note(self):
        return self.ctx.romacs_note([{'loaded': self.ask('(perfbench-loaded)'), **self.ctx.store_since(self.marks)}])

    def ask(self, form, timeout=60):
        return self.engine.ask(form, timeout)

    def counted(self, act, seconds, *, extra_pids=(), label='act'):
        if self.usage_log:
            self.ask('(progn (romacs-usage-log-flush) t)')
        try:
            return self.counted_alone(act, seconds, extra_pids)
        finally:
            if self.usage_log:
                self.ask(f'(progn (romacs-usage-log-note "perfbench" :act {common.parity_live.lisp_string(label)})'
                         ' (romacs-usage-log-flush) t)')

    def counted_alone(self, act, seconds, extra_pids):
        self.ask(f'(perfbench-gui-pause {seconds + 1.5})')
        started = time.time()
        pids = ','.join(map(str, (self.engine.process.pid, *extra_pids)))
        counter = subprocess.Popen(['perf', 'stat', '--per-thread', '-x,', '-e', 'instructions:u',
                                    '-p', pids],
                                   stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True, errors='replace')
        try:
            time.sleep(.25)
            act()
            time.sleep(.25)
        finally:
            counter.send_signal(signal.SIGINT)
            elapsed = time.time() - started
            _, err = counter.communicate(timeout=10)
        return common.thread_instructions(err, extra_pids), elapsed

    def idle_rate(self, seconds=3, *, extra_pids=()):
        instructions, elapsed = self.counted(lambda: time.sleep(seconds), seconds, extra_pids=extra_pids, label='idle')
        if instructions is None:
            raise common.Refused('idle counter not scheduled the whole time')
        return instructions / elapsed

    def phase(self, groups, gap, rate):
        self.ask('(perfbench-gui-reset)')

        def type_keys():
            for group in groups:
                self.engine.keys(group)
                time.sleep(gap)
        instructions, seconds = self.counted(type_keys, len(groups) * (gap + .1))
        latencies = self.ask('perfbench-gui-latencies') or []
        return {'instructions': (instructions - rate * seconds) / len(groups) if instructions is not None else None,
                'wall': common.median(latencies), 'keys': len(groups), 'samples': len(latencies)}

    def stop(self):
        self.engine.stop()
        shutil.rmtree(self.root, ignore_errors=True)


def shipped_figures(ctx, engine, inputs, wanted):
    """ENGINE's WANTED shipped-defaults rows, in one session as it ships."""
    repo, header, history = inputs
    cycle, visits = SESSION_THEMES[engine]
    symbols = lambda names: f"'({' '.join(names)})"  # noqa: E731
    figures = {}
    session = Session(ctx, engine, shipped=True)
    try:
        session.ask(f'(progn (load {common.parity_live.lisp_string(str(common.SESSION_LISP))} nil t t)'
                    f' (setq perfbench-session-repo {common.parity_live.lisp_string(str(repo))}'
                    f' perfbench-session-header {common.parity_live.lisp_string(str(header))}'
                    f' perfbench-session-history {common.parity_live.lisp_string(str(history))}'
                    f' perfbench-session-cycle {symbols(cycle)} perfbench-session-visits {symbols(visits)})'
                    f' {QUIET} t)')
        time.sleep(2)
        rate = session.idle_rate()
        for name, command, rounds, timeout, _ in SESSION_SHIPPED:
            if name not in wanted:
                continue
            rounds = min(ctx.runs, len(visits)) if command == 'theme-first' else rounds or ctx.runs
            figures[name] = session_row(session, name, lambda c=command, r=rounds, t=timeout:
                                        session_command(session, c, rate, r, t),
                                        f'(perfbench-session-abort (quote {command}))')
        if engine == 'romacs' and not session.stopped:
            figures['romacs_note'] = session.romacs_note()
    finally:
        session.stop()
    return figures


def session_rows(ctx, wanted, inputs):
    """The shipped-defaults rows WANTED: one session per engine."""
    results = {engine: ctx.attempt(engine, lambda e=engine: shipped_figures(ctx, e, inputs, wanted)) for engine in ctx.compared}
    romacs_note = results['romacs'].pop('romacs_note', 'Romacs: loads not checked, the session stopped answering')
    rows = []
    for name, *_ in SESSION_SHIPPED:
        if name not in wanted:
            continue
        engines = {e: results[e] if results[e].get('failed') else results[e][name] for e in ctx.compared}
        note = '; '.join(f'{common.ENGINE_NAMES[e]}: {engines[e]["failed"]}' for e in ('gnu', 'romacs') if engines[e].get('failed'))
        own = '; each engine on its own shipped themes' if 'theme switch' in name else ''
        made = common.row(name, 'session', 'run', engines['gnu'], engines['romacs'], ctx.runs,
                          '; '.join(filter(None, [note, common.check_note(engines), romacs_note + own])))
        rows.append(common.with_neomacs(made, engines))
    return rows


def headline_stop(session):
    """A timed-out transcript must release its private GUI promptly."""
    editor = session.engine.process
    if editor.poll() is None:
        editor.terminate()
        try:
            editor.wait(timeout=3)
        except subprocess.TimeoutExpired:
            editor.kill()
    session.stop()


def headline_gui_setup(ctx, engine, case, stack):
    """A private GUI and, on Romacs, the resident owner to count with it."""
    streaming = case.operation.startswith('stream')
    if streaming and engine == 'gnu' and ctx.headline.get('packages_error'):
        raise common.Refused(ctx.headline['packages_error'])
    session = Session(ctx, engine, shipped=True)
    stack.callback(headline_stop, session)
    files = (common.HEADLINE_LISP, common.HEADLINE_GUI)
    if case.operation != 'stream':
        files = (common.SESSION_LISP, *files)
    romacs = 't' if engine == 'romacs' else 'nil'
    if streaming:
        files += (common.HEADLINE_STREAM,)
        paths = ' '.join(common.parity_live.lisp_string(str(path)) for path in ctx.headline['packages'])
        init = f"(perfbench-headline-stream-init {romacs} '({paths}))"
    else:
        init = f'(perfbench-headline-gui-start {romacs} {common.parity_live.lisp_string(str(common.HEADLINE_LISP))})'
    loads = ' '.join(f'(load {common.parity_live.lisp_string(str(path))} nil t t)' for path in files)
    answer = session.ask(f'(progn {loads} {QUIET} {init})', common.HEADLINE_TIMEOUT)
    pid = None if streaming else answer
    rate = None if streaming else session.idle_rate(extra_pids=(pid,) if pid else ())
    return session, pid, rate


def headline_type_keys(session, done, fence_timeout=10):
    """Queue real keys until the job completes, then wait for the input fence."""
    process = session.engine.process
    sent, deadline = [], time.monotonic() + common.HEADLINE_TIMEOUT
    session.engine.keys(['-k', 'F5'])
    while not done.exists():
        if time.monotonic() >= deadline or process.poll() is not None:
            raise common.Refused('headline GUI job did not finish within the deadline')
        sent.append(time.time())
        session.engine.keys(['x'])
        time.sleep(.01)
    session.engine.keys(['-k', 'F8'])
    fence = done.with_name(done.name + '-keys')
    common.parity_live.wait(fence.exists, fence_timeout, 'headline input fence', process, .01)
    return sent


def headline_arm(ctx, session, case, done):
    done_name = common.parity_live.lisp_string(str(done))
    if case.operation == 'typing':
        path = common.parity_live.lisp_string(str(ctx.headline['typing']))
        session.ask(f'(perfbench-headline-gui-arm {path} {done_name})', common.HEADLINE_TIMEOUT)
        return '(perfbench-headline-gui-result)'
    chats, steps = common.headline.stream_steps(case)
    timeout = common.HEADLINE_LARGE_STREAM_SETUP_TIMEOUT if case.size >= 100_000_000 else common.HEADLINE_TIMEOUT
    pause = (2 * common.HEADLINE_TIMEOUT + 2 * common.headline_counters.SETTLE_TIMEOUT
             + common.headline_counters.IDLE_SECONDS + 30)
    session.ask(f'(progn (perfbench-headline-stream-arm {case.size} {chats} {steps} {common.headline.STREAM_GAP} {done_name})'
                f' (setq perfbench-headline-gui-external-resume t) (perfbench-gui-pause {pause}))', timeout)
    return '(perfbench-headline-stream-result)'


def headline_gui_figures(case, report, sent, counters):
    (start, end, stall, check, failure), received, *extra = report
    if failure:
        raise common.Refused(f'{case.operation} failed: {failure}')
    if case.operation in ('stream', 'stream-typing') and len(extra) != 3:
        raise common.Refused('missing streamed chunk and transcript measurements')
    result = {'wall': end - start, 'check': check} | counters
    if extra:
        times, sizes, _ = extra
        chats, steps = common.headline.stream_steps(case)
        if check != chats * steps or len(times) != check:
            raise common.Refused(f'expected {chats * steps} measured chunks, got {check}')
        if len(sizes) != chats or any(size < case.size for size in sizes):
            raise common.Refused(f'chat fixture is too small: {sizes}')
        result.update(sync_wall=statistics.mean(times), chunk_wall=times, transcript_bytes=sizes,
                      frame_pixels=extra[2], job_wall=end - start)
    if case.operation == 'stream':
        result['job_chunk_wall'] = (end - start - (check - 1) * common.headline.STREAM_GAP) / check
        return result
    received = received or []
    if len(received) != len(sent) or any(after < before for before, after in zip(sent, received)):
        raise common.Refused(f'could not pair keys: {len(sent)} sent, {len(received)} received')
    latencies = [after - before for before, after in zip(sent, received) if start <= before < end]
    return result | {'block': stall, 'key_latencies': latencies} | common.headline.key_metrics(latencies)


def headline_stream_counts(session, case, act):
    pid = session.engine.process.pid

    def cpu():
        return common.headline_counters.cpu_seconds(pid)

    resting = common.headline_counters.settle(cpu, minimum=common.headline_counters.ARM_SETTLE_MIN)
    idle = common.headline_counters.counted(pid, lambda: time.sleep(common.headline_counters.IDLE_SECONDS), allow_idle=True)

    def through_settle():
        act()
        common.headline_counters.settle(cpu, max(resting, idle.task_clock / idle.elapsed))

    work = common.headline_counters.counted(pid, through_settle)
    session.engine.keys(['-k', 'F9'])
    chats, steps = common.headline.stream_steps(case)
    return common.headline_counters.cost(work, idle, chats * steps, net=case.operation == 'stream')


def headline_gui_sample(ctx, case, prepared):
    session, pid, rate = prepared
    done = session.root / 'work' / ctx.scratch('.done').name
    form = headline_arm(ctx, session, case, done)
    sent = []

    def act():
        if case.operation == 'stream':
            session.engine.keys(['-k', 'F5'])
            common.parity_live.wait(done.exists, common.HEADLINE_TIMEOUT, 'headline stream result', session.engine.process, .01)
        else:
            fence_timeout = common.HEADLINE_TIMEOUT if case.operation == 'stream-typing' else 10
            sent.extend(headline_type_keys(session, done, fence_timeout))

    if case.operation == 'typing':
        instructions, elapsed = session.counted(act, common.HEADLINE_TIMEOUT + 10, extra_pids=(pid,) if pid else ())
        idle = rate * elapsed
        net = instructions - idle if instructions is not None else None
        counters = {'instructions': net if net and net > 0 else None, 'process_instructions': instructions,
                    'idle_instructions': idle}
    else:
        counters = headline_stream_counts(session, case, act)
    return headline_gui_figures(case, session.ask(form), sent, counters)


def headline_gui(ctx, case):
    with ExitStack() as stack:
        prepared, failures = {}, {}
        for engine in ('gnu', 'romacs'):
            try:
                prepared[engine] = headline_gui_setup(ctx, engine, case, stack)
            except common.SESSION_FAILURES as error:
                ctx.log(f'headline {case.name} {engine}', traceback.format_exc())
                failures[engine] = str(error).splitlines()[-1][:240]
        return batch.headline_rounds(ctx, case, lambda engine: headline_gui_sample(ctx, case, prepared[engine]), failures)


def run_headline(ctx, batch_fn, case):
    try:
        if ctx.gnu_build['commit'] != common.PIN:
            raise common.Refused(f'headline needs GNU at {common.PIN}, found {ctx.gnu_build["commit"]}')
        engines = headline_gui(ctx, case) if case.operation in common.headline.GUI else batch.headline_batch(ctx, batch_fn(), case)
    except common.SESSION_FAILURES as error:
        ctx.log(f'headline {case.name}', traceback.format_exc())
        engines = {name: common.headline.figures([], str(error)) for name in ('gnu', 'romacs')}
    return batch.headline_row(case, ctx.runs, engines)


def phase_medians(phases, **extra):
    return {'instructions': common.median(p['instructions'] for p in phases),
            'wall': common.median(p['wall'] for p in phases),
            'samples': sum(p['samples'] for p in phases), **extra}


def text_keys(session, path, group, rate, rounds):
    phases = []
    for _ in range(rounds):
        session.ask(f'(progn (find-file {common.parity_live.lisp_string(str(path))}) (goto-char (point-min)) t)')
        check_minibuffer_free(session, 'text_keys')
        time.sleep(.5)
        phases.append(session.phase([group] * KEYS_PER_ROUND, .12, rate))
    return phase_medians(phases, check=None)


def code_keys(session, path, ts, where, groups, gap, rate, rounds):
    phases, modes = [], []
    for _ in range(rounds):
        modes.append(session.ask(f'(perfbench-gui-visit {common.parity_live.lisp_string(str(path))} {"t" if ts else "nil"}'
                                 f' (quote {where}))', 120))
        check_minibuffer_free(session, f'code_keys {path.name}')
        time.sleep(1.5)
        phases.append(session.phase([groups[k % len(groups)] for k in range(KEYS_PER_ROUND)], gap, rate))
    return phase_medians(phases, check=modes[0])


def completion(session, directory, prompt, typed, display, rate, rounds):
    session.ask(f'(progn (setq icomplete-compute-delay 0) {display}'
                f' (with-current-buffer (window-buffer (selected-window)) (setq default-directory'
                f' {common.parity_live.lisp_string(str(directory) + "/")})) t)')
    phases, check, candidates = [], None, None
    for _ in range(rounds):
        session.engine.keys(prompt)
        common.parity_live.wait(lambda: session.ask('(minibufferp (window-buffer (selected-window)))'), 30,
                                'the prompt', session.engine.process)
        time.sleep(1)
        phases.append(session.phase([['-k', KEYSYM[c]] if c in KEYSYM else [c] for c in typed], .3, rate))
        check = os.path.basename(session.ask('(minibuffer-contents-no-properties)'))
        candidates = session.ask('(safe-length (completion-all-sorted-completions))')
        session.engine.keys(CTRL(['g']))
        time.sleep(.5)
    return phase_medians(phases, check=check, candidates=candidates)


def comparison_figures(ctx, engine, repo, wanted):
    figures = {}
    session = Session(ctx, engine)
    try:
        text = session.root / 'work/text.txt'
        text.write_text(TEXT)
        session.ask(f'(progn {QUIET} {FIDO} (setq icomplete-compute-delay 0) t)')
        time.sleep(2)
        rate = session.idle_rate()
        rounds = ctx.runs
        for name, group in TEXT_KEYS.items():
            if name in wanted:
                figures[name] = session_row(session, name, lambda g=group: text_keys(session, text, g, rate, rounds), RECOVER)
        for name, path, ts, where, groups, gap, _ in CODE_KEYS:
            if name in wanted:
                figures[name] = session_row(session, name, lambda p=repo / path, s=ts, w=where, g=groups, k=gap:
                                            code_keys(session, p, s, w, g, k, rate, rounds), RECOVER)
        for name, prompt, typed, display, _ in COMPLETIONS:
            if name in wanted and (display != 'layer' or engine == 'romacs'):
                figures[name] = session_row(session, name, lambda p=prompt, y=typed, d=display:
                                            completion(session, ctx.fixtures / 'd5000', p, y, LAYER if d == 'layer' else FIDO,
                                                       rate, rounds), RECOVER)
        if engine == 'romacs' and not session.stopped:
            figures['romacs_note'] = session.romacs_note()
    finally:
        session.stop()
    return figures


def key_note(name, engines):
    samples = ', '.join(f'{common.ENGINE_NAMES[e]} {f["samples"]}' for e, f in engines.items() if f.get('samples') is not None)
    note = f'{KEYS_PER_ROUND} keys a round, latencies {samples}'
    completion_ = next((c for c in COMPLETIONS if c[0] == name), None)
    if completion_:
        candidates = ', '.join(f'{common.ENGINE_NAMES[e]} {f["candidates"]}' for e, f in engines.items() if 'candidates' in f)
        own = "Romacs only: its default completion (the layer, fzf); " if completion_[3] == 'layer' else 'fido-vertical; '
        note = f'{own}the keys of {completion_[2]}, latencies {samples}; candidates {candidates}'
    code = next((c for c in CODE_KEYS if c[0] == name), None)
    if code:
        note = f'from the {code[3]}, each round in the file visited afresh; {note}'
    return note


def key_rows(ctx, wanted, inputs, ordered_names):
    """The comparison session's WANTED per-key rows: one session per engine."""
    results = {engine: ctx.attempt(engine, lambda e=engine: comparison_figures(ctx, e, inputs[0], wanted))
               for engine in ctx.compared}
    romacs_note = results['romacs'].pop('romacs_note', 'Romacs: loads not checked, the session stopped answering')
    names = set(TEXT_KEYS) | {c[0] for c in CODE_KEYS + COMPLETIONS}
    rows = []
    for name in (n for n in ordered_names if n in wanted and n in names):
        engines = {e: r if r.get('failed') else r[name] for e, r in results.items() if r.get('failed') or name in r}
        failed = '; '.join(f'{common.ENGINE_NAMES[e]}: {f["failed"]}' for e, f in engines.items() if f.get('failed'))
        made = common.row(name, 'gui', 'key', engines.get('gnu'), engines.get('romacs'), ctx.runs,
                          '; '.join(filter(None, [failed, common.check_note(engines), key_note(name, engines), romacs_note])))
        rows.append(common.with_neomacs(made, engines))
    return rows


__all__ = [
    'ALT', 'CODE_KEYS', 'COMPLETIONS', 'CTRL', 'FIDO', 'GL_ENGINES', 'GNU_THEMES', 'HEADER_LINES',
    'KEYS_PER_ROUND', 'KEYSYM', 'LAUNCH', 'LAUNCH_PERIOD', 'LAYER', 'QUIET', 'RECOVER',
    'SESSION_METRICS', 'SESSION_SHIPPED', 'SESSION_THEMES', 'Session', 'TEXT', 'TEXT_KEYS',
    'check_minibuffer_free', 'code_keys', 'comparison_figures', 'completion', 'fresh_session_dirs',
    'generated_header', 'gui_init', 'headline_arm', 'headline_gui', 'headline_gui_figures',
    'headline_gui_sample', 'headline_gui_setup', 'headline_stop', 'headline_stream_counts',
    'headline_type_keys', 'key_note', 'key_rows', 'launch_rows', 'launch_samples',
    'parse_session_result', 'phase_medians', 'recorded', 'recorded_instructions', 'run_headline',
    'session_command', 'session_inputs', 'session_medians', 'session_row', 'session_rows',
    'shipped_figures', 'text_keys', 'tree_cpu',
]
