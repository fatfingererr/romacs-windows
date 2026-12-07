"""One `claude -p' session of one task on one arm, and nothing of it left.

The session runs in a new directory under SESSIONS (short: Chromium's
socket paths must fit 108 bytes) holding a copy of the fixtures; its MCP
server runs with HOME, XDG and TMPDIR there and no D-Bus.  Every process
it starts carries a marker in its environment: they are sampled while it
runs (a process whose HOME is not the session's is a violation) and
ended after it, TERM first and KILL what is left, wherever it moved
(npm servers start Chromium in a session of its own).
"""
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import threading
import time
import uuid

import arms as arms_lib
import scoring
import tasks_lib
import transcript

SESSIONS = Path(os.environ.get('ROMACS_AGENTBENCH_SESSIONS', '~/.cache/romacs-agentbench/s')).expanduser()
GRACE = 5


def load():
    return float(Path('/proc/loadavg').read_text().split()[0])


def environ(pid):
    try:
        raw = Path(f'/proc/{pid}/environ').read_bytes()
    except OSError:
        return None
    return dict(item.split('=', 1) for item in raw.decode('utf-8', 'replace').split('\0') if '=' in item)


def marked(marker):
    """The pids of live processes whose environment carries MARKER."""
    found = []
    for entry in Path('/proc').iterdir():
        if entry.name.isdigit():
            env = environ(entry.name)
            if env and env.get(arms_lib.MARKER) == marker:
                found.append(int(entry.name))
    return found


def comm(pid):
    try:
        return Path(f'/proc/{pid}/comm').read_text().strip()
    except OSError:
        return '?'


class Watch:
    """Samples, every 2 s while a session runs, the load and the marked
    processes: which ran, and which had a HOME, TMPDIR or D-Bus other
    than the session's."""

    def __init__(self, marker, directory, harness_pid):
        self.marker, self.directory, self.harness_pid = marker, str(directory), harness_pid
        self.peak, self.seen, self.violations = load(), set(), set()
        self.done = threading.Event()
        self.thread = threading.Thread(target=self.sample, daemon=True)
        self.thread.start()

    def sample(self):
        while True:
            self.peak = max(self.peak, load())
            for pid in marked(self.marker):
                if pid == self.harness_pid:
                    continue
                env = environ(pid) or {}
                self.seen.add(comm(pid))
                private = (env.get('HOME', '').startswith(self.directory) and env.get('TMPDIR', '').startswith(self.directory)
                           and env.get('DBUS_SESSION_BUS_ADDRESS') == 'unix:path=/nonexistent')
                if not private:
                    self.violations.add(f'{comm(pid)} HOME={env.get("HOME")} TMPDIR={env.get("TMPDIR")}')
            if self.done.wait(2):
                return

    def stop(self):
        self.done.set()
        self.thread.join()
        return max(self.peak, load())


def end_group(process, marker):
    """End the session's processes: TERM its group, give them GRACE seconds
    to close their browsers, then KILL the group and every marked process
    left.  The pids still alive after that."""
    for sig, wait in ((signal.SIGTERM, GRACE), (signal.SIGKILL, 2)):
        try:
            os.killpg(process.pid, sig)
        except ProcessLookupError:
            pass
        if sig == signal.SIGKILL:
            for pid in marked(marker):
                try:
                    os.kill(pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
        deadline = time.time() + wait
        while time.time() < deadline and (process.poll() is None or marked(marker)):
            time.sleep(.5)
    process.wait()
    return marked(marker)


def claude_argv(model, effort, config, schema, arm, system):
    argv = ['claude', '-p', '--model', model, '--effort', effort, '--output-format', 'stream-json', '--verbose',
            '--tools', '', '--strict-mcp-config', '--mcp-config', str(config), '--setting-sources', '',
            '--no-session-persistence', '--system-prompt', system, '--json-schema', json.dumps(schema),
            '--allowedTools', *arm.allowed()]
    if arm.denied():
        argv += ['--disallowedTools', *arm.denied()]
    return argv


def run(arm, model, task, server, fixtures, settings, stream):
    """One session of TASK on ARM with MODEL: its record.  SETTINGS has
    effort, timeout and system."""
    SESSIONS.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix='s', dir=SESSIONS))
    marker = uuid.uuid4().hex
    try:
        shutil.copytree(fixtures, directory / 'fixtures')
        (directory / 'home').mkdir()
        server.meta_dir = str(directory / 'fixtures')
        config = directory / 'mcp.json'
        config.write_text(json.dumps(arm.session(directory, marker)))
        server.take()
        started = time.time()
        with stream.open('w') as out:
            process = subprocess.Popen(
                claude_argv(model, settings['effort'], config, task['answer'], arm, settings['system']),
                cwd=directory, env={**arms_lib.headless_env(), arms_lib.MARKER: marker}, stdin=subprocess.PIPE,
                stdout=out, stderr=subprocess.STDOUT, text=True, start_new_session=True)
            watch = Watch(marker, directory, process.pid)
            try:
                process.stdin.write(tasks_lib.prompt(task, server.base))
                process.stdin.close()
                try:
                    process.wait(settings['timeout'])
                    timed_out = False
                except subprocess.TimeoutExpired:
                    timed_out = True
                wall = time.time() - started
                leftovers = end_group(process, marker)
            finally:
                peak = watch.stop()
        figures = transcript.parse(stream.read_text(errors='replace').splitlines())
        events = server.take()
        problem = arm.offered_problem(figures.pop('offered'))
        status, why = scoring.classify(task, figures, events, timed_out, settings['timeout'], problem,
                                       process.returncode)
        return {'arm': arm.name, 'model': model, 'task': task['id'], 'status': status, 'why': why,
                'wall': round(wall, 2), 'load': round(peak, 2), 'events': len(events), 'tools_problem': problem,
                'processes': sorted(watch.seen), 'violations': sorted(watch.violations),
                'leftovers': [f'{pid} {comm(pid)}' for pid in leftovers], **figures}
    finally:
        shutil.rmtree(directory, ignore_errors=True)


# Names of what a browser or its MCP server leaves behind when not ended
# cleanly: in /tmp, in ~/.cache and as downloads.
LEAK_PATTERNS = ('chrom', 'playwright', 'puppeteer', 'devtools', 'agentbench', 'scoped_dir', 'cef')


def snapshot():
    """The entries a leak would add: /tmp and ~/.cache matching
    LEAK_PATTERNS, and ~/Downloads."""
    entries = set()
    for base, every in ((Path('/tmp'), False), (Path.home() / '.cache', False), (Path.home() / 'Downloads', True)):
        try:
            names = os.listdir(base)
        except OSError:
            continue
        entries |= {str(base / n) for n in names if every or any(p in n.lower() for p in LEAK_PATTERNS)}
    return entries


def leaks(before):
    """What appeared since BEFORE (a `snapshot'), less this harness's own
    cache: chromium, playwright and similar entries, and new downloads."""
    own = str(Path.home() / '.cache' / 'romacs-agentbench')
    return sorted(e for e in snapshot() - before if e != own)
