"""Running the compatibility journeys (journeys.py) on one binary, for tools/compat.

Each journey runs in a fresh session: a private HOME holding the fixtures
(fixtures/ as ~/j, every file's time fixed), a private compositor (labwc on
Wayland, keys by wtype; Xvfb on X11, keys by XTest), `--loadup' from a world
store prepared once for the binary, and an init that loads parity_probe.el
and compat-capture.el.  The keys go through the compositor as a person's do;
at the end `compat-capture' records the state, paths under HOME as ~.  Each
journey runs REPEAT times; the runs' states are recorded side by side, and
tools/compat compare tells a flake from a miss.
"""
import ctypes
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import parity_live  # noqa: E402
from parity_live import Engine, private_tree, read_sexp, plist, lisp_string, wait  # noqa: E402
import journeys  # noqa: E402

CAPTURE = HERE / 'compat-capture.el'
FIXTURES = HERE / 'fixtures'
FIXED_TIME = 1767225600  # 2026-01-01T00:00:00Z: every fixture file's time
NAMED = {'RET': 'Return', 'SPC': 'space', 'TAB': 'Tab', 'DEL': 'BackSpace', 'ESC': 'Escape'}
MODIFIERS = {'C': 'ctrl', 'M': 'alt', 'S': 'shift'}


# --- keys --------------------------------------------------------------------

def key_group(token):
    """wtype's arguments for one `kbd' key: `C-x', `M-DEL', `<f3>', `a'."""
    mods = []
    while len(token) > 2 and token[1] == '-' and token[0] in MODIFIERS:
        mods.append(MODIFIERS[token[0]])
        token = token[2:]
    if token in NAMED:
        base = ['-k', NAMED[token]]
    elif token.startswith('<') and token.endswith('>') and len(token) > 2:
        name = token[1:-1]
        base = ['-k', {'next': 'Next', 'prior': 'Prior', 'home': 'Home', 'end': 'End'}.get(name, name.capitalize())]
    elif len(token) == 1:
        base = [token]
    else:
        raise ValueError(f'not a key: {token!r}')
    group = []
    for mod in mods:
        group += ['-M', mod]
    group += base
    for mod in reversed(mods):
        group += ['-m', mod]
    return group


def groups(keys):
    """The wtype argument groups KEYS types, one a key.  KEYS wholly in
    double quotes is text, typed as written as one group; a bare word of
    several letters or digits that is no key's name is typed letter by
    letter as one group."""
    if len(keys) >= 2 and keys[0] == keys[-1] == '"':
        return [[keys[1:-1]]]
    return [[token] if len(token) > 1 and token.isalnum() and token not in NAMED else key_group(token)
            for token in keys.split()]


# --- X11: Xvfb and XTest -----------------------------------------------------

class XTest:
    """Keys into a private X server through the XTest extension."""
    MOD_KEYSYMS = {'ctrl': 'Control_L', 'alt': 'Alt_L', 'shift': 'Shift_L'}

    def __init__(self, display):
        self.x11 = ctypes.CDLL('libX11.so.6')
        self.xtst = ctypes.CDLL('libXtst.so.6')
        c = ctypes
        for name, argtypes, restype in (('XOpenDisplay', [c.c_char_p], c.c_void_p),
                                        ('XCloseDisplay', [c.c_void_p], c.c_int),
                                        ('XSync', [c.c_void_p, c.c_int], c.c_int),
                                        ('XFlush', [c.c_void_p], c.c_int),
                                        ('XStringToKeysym', [c.c_char_p], c.c_ulong),
                                        ('XKeysymToKeycode', [c.c_void_p, c.c_ulong], c.c_ubyte),
                                        ('XKeycodeToKeysym', [c.c_void_p, c.c_ubyte, c.c_int], c.c_ulong),
                                        ('XDefaultRootWindow', [c.c_void_p], c.c_ulong),
                                        ('XQueryTree', [c.c_void_p, c.c_ulong, c.POINTER(c.c_ulong),
                                                        c.POINTER(c.c_ulong), c.POINTER(c.POINTER(c.c_ulong)),
                                                        c.POINTER(c.c_uint)], c.c_int),
                                        ('XFetchName', [c.c_void_p, c.c_ulong, c.POINTER(c.c_char_p)], c.c_int),
                                        ('XFree', [c.c_void_p], c.c_int),
                                        ('XSetInputFocus', [c.c_void_p, c.c_ulong, c.c_int, c.c_ulong], c.c_int)):
            function = getattr(self.x11, name)
            function.argtypes, function.restype = argtypes, restype
        self.xtst.XTestFakeKeyEvent.argtypes = [c.c_void_p, c.c_uint, c.c_int, c.c_ulong]
        self.xtst.XTestFakeMotionEvent.argtypes = [c.c_void_p, c.c_int, c.c_int, c.c_int, c.c_ulong]
        self.display = self.x11.XOpenDisplay(display.encode())
        if not self.display:
            raise RuntimeError(f'cannot open X display {display}')

    def close(self):
        self.x11.XCloseDisplay(self.display)

    def code(self, keysym):
        """KEYSYM's keycode and whether Shift reaches it."""
        code = self.x11.XKeysymToKeycode(self.display, keysym)
        if not code:
            raise RuntimeError(f'no keycode for keysym {keysym:#x}')
        return code, self.x11.XKeycodeToKeysym(self.display, code, 0) != keysym

    def event(self, code, down):
        self.xtst.XTestFakeKeyEvent(self.display, code, down, 0)
        self.x11.XSync(self.display, 0)
        time.sleep(.004)

    def tap(self, keysym, held):
        code, shift = self.code(keysym)
        shifted = shift and 'shift' not in held
        if shifted:
            self.event(self.code(self.x11.XStringToKeysym(b'Shift_L'))[0], 1)
        self.event(code, 1)
        self.event(code, 0)
        if shifted:
            self.event(self.code(self.x11.XStringToKeysym(b'Shift_L'))[0], 0)

    def focus(self):
        """Give the editor's top-level window (its title names Romacs) the
        keyboard focus, which no window manager gives it here."""
        c = ctypes
        root = self.x11.XDefaultRootWindow(self.display)
        parent, count = c.c_ulong(), c.c_uint()
        children = c.POINTER(c.c_ulong)()
        self.x11.XQueryTree(self.display, root, c.byref(c.c_ulong()), c.byref(parent), c.byref(children),
                            c.byref(count))
        found = False
        try:
            for i in range(count.value):
                name = c.c_char_p()
                if self.x11.XFetchName(self.display, children[i], c.byref(name)) and name.value:
                    title = name.value
                    self.x11.XFree(name)
                    if b'Romacs' in title:
                        self.x11.XSetInputFocus(self.display, children[i], 2, 0)
                        self.x11.XSync(self.display, 0)
                        found = True
        finally:
            if children:
                self.x11.XFree(children)
        if not found:
            raise RuntimeError('X11: no window titled Romacs to focus')
        self.focused = True

    def type_group(self, group):
        """Type one wtype argument group."""
        if not getattr(self, 'focused', False):
            self.focus()
        held, args = [], iter(group)
        for arg in args:
            if arg in ('-M', '-m'):
                mod = next(args)
                code = self.code(self.x11.XStringToKeysym(self.MOD_KEYSYMS[mod].encode()))[0]
                self.event(code, 1 if arg == '-M' else 0)
                held = held + [mod] if arg == '-M' else [m for m in held if m != mod]
            elif arg == '-k':
                self.tap(self.x11.XStringToKeysym(next(args).encode()), held)
            elif arg in ('-d', '-s'):
                time.sleep(int(next(args)) / 1000)
            else:
                for char in arg:
                    self.tap(ord(char) if ord(char) < 0x100 else 0x1000000 + ord(char), held)


def free_display():
    for number in range(140, 400):
        if not Path(f'/tmp/.X11-unix/X{number}').exists() and not Path(f'/tmp/.X{number}-lock').exists():
            with socket.socket() as probe:
                if probe.connect_ex(('127.0.0.1', 6000 + number)) != 0:
                    return number
    raise RuntimeError('no free X display number')


class X11Engine(Engine):
    """An editor on a private Xvfb, typed into through XTest."""

    def spawn(self, tools):
        self.tools = tools
        xvfb = Path(os.environ.get('ROMACS_DISPLAY_TOOLS', '')) / 'Xvfb'
        if not xvfb.is_file():
            raise RuntimeError('X11 needs ROMACS_DISPLAY_TOOLS naming a directory with Xvfb')
        number = free_display()
        log = (self.root / 'compositor.log').open('w')
        self.processes.append(subprocess.Popen([str(xvfb), f':{number}', '-screen', '0', '1600x1000x24',
                                                '-nolisten', 'tcp', '-nolock', '-noreset'],
                                               cwd=self.root, stdout=log, stderr=log, start_new_session=True))
        wait(lambda: Path(f'/tmp/.X11-unix/X{number}').exists(), 15, 'Xvfb', self.processes[0])
        self.env.pop('WAYLAND_DISPLAY', None)
        self.env.update(DISPLAY=f':{number}', GDK_BACKEND='x11')
        if self.editor_runtime:
            self.env['XDG_RUNTIME_DIR'] = str(self.editor_runtime)
        self.xtest = XTest(f':{number}')
        self.started = time.time()
        output = (self.root / 'engine.log').open('w')
        self.process = subprocess.Popen(self.argv, env=self.env, cwd=self.root / 'work', stdin=subprocess.DEVNULL,
                                        stdout=output, stderr=output, start_new_session=True)
        self.processes.append(self.process)
        return self

    def keys(self, *groups):
        for group in groups:
            self.xtest.type_group(group)

    def fit_grid(self):
        """Nothing: with no window manager the frame keeps the size it
        asks for, the same in every run of a build, and a build that asks
        for another shows it as a difference in the windows' sizes."""

    def stop(self):
        if getattr(self, 'xtest', None):
            self.xtest.close()
            self.xtest = None
        super().stop()


# --- a session -----------------------------------------------------------------

def init_source(extra_load, extra_init):
    load = ''.join(f'(add-to-list (quote load-path) {lisp_string(d)})\n' for d in extra_load)
    return f''';; -*- lexical-binding: t -*-
{load}(setq inhibit-startup-screen t)
(load {lisp_string(str(parity_live.PROBE))} nil t)
(load {lisp_string(str(CAPTURE))} nil t)
(condition-case err (progn {extra_init.strip() or 't'})
  (error (with-temp-file (expand-file-name "init-error" parity-probe-dir) (prin1 err (current-buffer)))))
(with-temp-file (expand-file-name "alive" parity-probe-dir) (insert (number-to-string (float-time))))
'''


def fixtures(home):
    """fixtures/ copied to HOME/j, every file and directory's times fixed."""
    target = home / 'j'
    shutil.copytree(FIXTURES, target)
    for path in sorted(target.rglob('*'), reverse=True) + [target]:
        os.utime(path, (FIXED_TIME, FIXED_TIME))


def prepare_world(binary, store, base, log):
    """The world store every session of BINARY boots from, built once."""
    if (store / 'ready').exists():
        return store
    store.mkdir(parents=True, exist_ok=True)
    root, home, env = private_tree('world', base, parity_live.TOOLS)
    started = time.monotonic()
    done = subprocess.run([str(binary), '--loadup', '--world-store', str(store), '--world-build'], env=env,
                          cwd=root / 'work', stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=1200)
    shutil.rmtree(root, ignore_errors=True)
    if done.returncode != 0:
        raise RuntimeError(f'world build failed ({done.returncode}): {done.stderr[-400:]}')
    (store / 'ready').write_text(f'{time.monotonic() - started:.1f}\n')
    log(f'world for {binary} built in {time.monotonic() - started:.0f}s')
    return store


def short_runtime():
    shared = Path(f'/run/user/{os.getuid()}')
    return shared if shared.is_dir() else Path('/tmp')


def start(binary, display, journey, store, base, extra_load, timeout):
    root, home, env = private_tree('cj', base, parity_live.TOOLS)
    fixtures(home)
    (home / '.config/romacs').mkdir(parents=True)
    extra_env, extra_init = journey['prepare'](home) if journey.get('prepare') else ({}, '')
    (home / '.config/romacs/init.el').write_text(init_source(extra_load, extra_init))
    env.update(extra_env)
    env.update(ROMACS_GUI_FONT='Iosevka', ROMACS_GUI_FONT_SIZE='14')
    for key in ('ROMACS_GNU_SOURCE', 'ROMACS_LISP_DIR'):
        if os.environ.get(key):
            env[key] = os.environ[key]
    argv = [str(binary), '--loadup', '--world-store', str(store)]
    cls = X11Engine if display == 'x11' else Engine
    engine = cls('romacs', argv, root, None, env, timeout)
    engine.home = home
    # A short runtime directory: the sockets the editor makes under it
    # (an agent's supervisor's among them) must fit in 107 bytes.
    engine.editor_runtime = Path(tempfile.mkdtemp(prefix='cj-', dir=short_runtime()))
    try:
        engine.start(parity_live.TOOLS)
        failed = root / 'probe/init-error'
        if failed.exists():
            raise RuntimeError(f'journey init signalled {failed.read_text()[:300]}')
    except BaseException:
        engine.stop()
        shutil.rmtree(root, ignore_errors=True)
        shutil.rmtree(engine.editor_runtime, ignore_errors=True)
        raise
    return engine


def press_raw(engine, keys):
    """Type KEYS that a running command reads, waiting until they are read."""
    for group in groups(keys):
        target = engine.ask('num-nonmacro-input-events') + parity_live.inputs(group)
        engine.keys(group)
        wait(lambda: engine.ask(f'(>= num-nonmacro-input-events {target})'), engine.timeout,
             f'raw keys {keys}', engine.process, .02)


def settle(engine, timeout=30):
    """Wait until input is drained and no one-shot timer is due soon."""
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        ready = plist(engine.ask('(parity-probe-ready (lambda () t))'))
        if ready.get('ready'):
            return True
        time.sleep(.1)
    return False


def clipboard(engine, step, extras):
    env = dict(engine.env)
    if 'paste' in step:
        done = subprocess.run(['wl-paste', '--no-newline'], env=env, capture_output=True, text=True, timeout=10)
        extras['pasted'] = done.stdout
    else:
        copier = subprocess.Popen(['wl-copy', '--foreground', step['copy']], env=env, start_new_session=True,
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        engine.processes.insert(0, copier)
        time.sleep(.5)


TRACE = ('(list (buffer-name (window-buffer (selected-window))) (current-message)'
         ' (and (active-minibuffer-window) (with-current-buffer (window-buffer (active-minibuffer-window))'
         ' (minibuffer-contents-no-properties)))'
         ' (with-current-buffer (window-buffer (selected-window))'
         ' (buffer-substring-no-properties (line-beginning-position) (line-end-position))))')


def drive(engine, journey, extras, trace=None):
    """Type JOURNEY's steps; TRACE, if given, is called with each step and
    the selected buffer, echo area, minibuffer and current line after it."""
    engine.ask('(progn (parity-probe-step) t)')
    for step in journey['steps']:
        perform(engine, step, extras)
        if trace:
            trace(step, engine.ask(TRACE))


def perform(engine, step, extras):
    """Carry out one step (journeys.py names the kinds)."""
    if isinstance(step, str):
        engine.press(*groups(step))
    elif 'raw' in step:
        press_raw(engine, step['raw'])
    elif 'send' in step:
        engine.keys(*groups(step['send']))
    elif 'eval' in step:
        engine.ask(step['eval'])
    elif 'sleep' in step:
        time.sleep(step['sleep'])
    elif 'until' in step:
        form = f"(with-current-buffer (window-buffer (selected-window)) {step['until']})"
        wait(lambda: engine.ask(form), engine.timeout, step['until'], engine.process, .05)
    elif 'paste' in step or 'copy' in step:
        clipboard(engine, step, extras)


def normal(value):
    """The probe's reply as JSON-ready data: plists become dicts."""
    if isinstance(value, list):
        if value and isinstance(value[0], parity_live.Sym) and str(value[0]).startswith(':') and len(value) % 2 == 0:
            return {str(value[i])[1:]: normal(value[i + 1]) for i in range(0, len(value), 2)}
        return [normal(v) for v in value]
    if isinstance(value, parity_live.Sym):
        return str(value)
    return value


def run_once(binary, display, journey, store, base, extra_load, timeout, trace=None):
    engine = None
    try:
        engine = start(binary, display, journey, store, base, extra_load, timeout)
        engine.fit_grid()
        if journey.get('visit'):
            engine.ask(f'(progn (find-file {lisp_string(str(engine.home / "j" / journey["visit"]))}) t)')
        if journey.get('setup'):
            engine.ask(journey['setup'])
        extras = {}
        drive(engine, journey, extras, trace)
        settled = settle(engine)
        time.sleep(.3)
        state = normal(engine.ask('(compat-capture)', 120))
        state.update(extras)
        if not settled:
            state['unsettled'] = True
        return state, None
    except Exception as error:  # noqa: BLE001
        reason = f'{type(error).__name__}: {error}'
        try:
            state = normal(engine.ask('(compat-capture)', 20)) if engine is not None else None
            reason += f' (then: selected {state["selected"]}, echo {state["echo"]!r}, buffers '
            reason += ' '.join(b['name'] for b in state['buffers']) + ')'
        except Exception:  # noqa: BLE001
            pass
        return None, reason
    finally:
        if engine is not None:
            engine.stop()
            shutil.rmtree(engine.root, ignore_errors=True)
            shutil.rmtree(engine.editor_runtime, ignore_errors=True)


def run(binary, external, out, displays, only, repeat, log, previous=None, timeout=60):
    """Every journey on every display, REPEAT times: {DISPLAY:NAME: {runs, error}}."""
    names = {j['name'] for j in journeys.ALL}
    results = {k: v for k, v in (previous or {}).items() if k.split(':', 1)[1] in names}
    # Under OUT, not /tmp: the sessions' trees are many, and /tmp is a
    # shared tmpfs with a per-user quota.
    base = Path(tempfile.mkdtemp(prefix='cj-', dir=out))
    try:
        store = prepare_world(binary, out / 'world-store', base, log)
        for display in displays:
            if display == 'x11' and not os.environ.get('ROMACS_DISPLAY_TOOLS'):
                log('X11 skipped: ROMACS_DISPLAY_TOOLS is not set')
                continue
            for journey in journeys.ALL:
                if only and journey['name'] not in only:
                    continue
                key = f'{display}:{journey["name"]}'
                if display not in journey.get('displays', (display,)):
                    continue
                package = external.get(journey.get('package'), {}) if journey.get('package') else {}
                runs, errors = [], []
                for _ in range(repeat):
                    state, error = run_once(binary, display, journey, store, base, package.get('load', []), timeout)
                    if error:
                        errors.append(error)
                    else:
                        runs.append(state)
                results[key] = dict(runs=runs, error='; '.join(errors) or None, package=journey.get('package'))
                verdict = 'error' if errors else ('stable' if all(r == runs[0] for r in runs) else 'FLAKY')
                log(f'journey {key}: {verdict}{": " + errors[0][:200] if errors else ""}')
    finally:
        shutil.rmtree(base, ignore_errors=True)
    return results


def main():
    """`journeys_live.py trace BINARY JOURNEY [--display x11] [--units FILE]': run one
    journey once, printing the state after each step (for writing journeys)."""
    import argparse
    import json
    parser = argparse.ArgumentParser(description=main.__doc__)
    parser.add_argument('command', choices=['trace'])
    parser.add_argument('binary', type=Path)
    parser.add_argument('journey')
    parser.add_argument('--display', default='wayland')
    parser.add_argument('--units')
    parser.add_argument('--out', type=Path, default=Path.home() / '.cache/romacs/compat-trace')
    args = parser.parse_args()
    external = json.loads(Path(args.units).read_text()) if args.units else {}
    journey = next(j for j in journeys.ALL if j['name'] == args.journey)
    args.out.mkdir(parents=True, exist_ok=True)
    store = prepare_world(args.binary.resolve(), args.out / 'world-store', args.out, print)
    base = Path(tempfile.mkdtemp(prefix='cj-', dir=args.out))
    load = external.get(journey.get('package'), {}).get('load', [])
    try:
        state, error = run_once(args.binary.resolve(), args.display, journey, store, base, load, 60,
                                lambda step, seen: print(f'{step!r:50} -> {seen!r}', flush=True))
    finally:
        shutil.rmtree(base, ignore_errors=True)
    print(error or json.dumps(state, indent=1, ensure_ascii=False)[:3000])


if __name__ == '__main__':
    main()
