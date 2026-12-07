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

SESSIONS = arms_lib.SESSIONS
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


def stat(pid):
    """(parent pid, start time) of PID, or None once it is gone."""
    try:
        fields = Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()
    except (OSError, IndexError):
        return None
    return int(fields[1]), fields[19]


def processes():
    """{pid: (parent pid, start time)} of every live process."""
    found = {}
    for entry in Path('/proc').iterdir():
        if entry.name.isdigit() and (known := stat(entry.name)):
            found[int(entry.name)] = known
    return found


class Watch:
    """Samples, every 2 s while a session runs, the load and the session's
    processes: the descendants of its harness, kept by pid and start time
    (Chromium leaves its session and rewrites its environment, so neither
    its group nor its marker finds it), and the marked ones whose HOME,
    TMPDIR or D-Bus is not the session's.  A pid counts as the session's
    only while its start time is the one it was seen with, so a reused pid
    is never signalled; `scan' and `alive' hold a lock, as the sampler
    runs beside them."""

    def __init__(self, marker, directory, harness_pid):
        self.marker, self.directory, self.harness_pid = marker, str(directory), harness_pid
        self.harness_started = (stat(harness_pid) or (None, None))[1]
        self.peak, self.seen, self.violations, self.tree = load(), set(), set(), {}
        self.lock = threading.Lock()
        self.done = threading.Event()
        self.thread = threading.Thread(target=self.sample, daemon=True)
        self.thread.start()

    def mine(self, live):
        """The pids in LIVE that are the session's: tracked ones with the
        start time they were seen with, and the harness while it is the
        process it was."""
        pids = {pid for pid, started in self.tree.items() if live.get(pid, (None, None))[1] == started}
        if live.get(self.harness_pid, (None, None))[1] == self.harness_started:
            pids.add(self.harness_pid)
        return pids

    def scan(self):
        with self.lock:
            self.peak = max(self.peak, load())
            live = processes()
            for pid in marked(self.marker):
                if pid in live and pid != self.harness_pid:
                    self.tree[pid] = live[pid][1]
            roots = self.mine(live)
            changed = True
            while changed:  # children, grandchildren...
                changed = False
                for pid, (parent, started) in live.items():
                    if parent in roots and pid not in roots:
                        self.tree[pid] = started
                        roots.add(pid)
                        changed = True
            for pid in marked(self.marker):
                if pid == self.harness_pid or (env := environ(pid)) is None:  # gone since it was found
                    continue
                private = (env.get('HOME', '').startswith(self.directory)
                           and env.get('TMPDIR', '').startswith(self.directory)
                           and env.get('DBUS_SESSION_BUS_ADDRESS') == 'unix:path=/nonexistent')
                if not private:
                    self.violations.add(f'{comm(pid)} HOME={env.get("HOME")} TMPDIR={env.get("TMPDIR")}')
            self.seen |= {comm(pid) for pid in self.mine(live) - {self.harness_pid}}

    def sample(self):
        while True:
            self.scan()
            if self.done.wait(2):
                return

    def alive(self):
        """The session's processes still running, the harness aside."""
        with self.lock:
            return sorted(self.mine(processes()) - {self.harness_pid})

    def stop(self):
        self.done.set()
        self.thread.join()
        return max(self.peak, load())


def end_group(process, watch):
    """End the session's processes: TERM its group (while its leader is
    not reaped, so its pid is still its own) and every process of it, give
    them GRACE seconds to close their browsers, then KILL what is left
    wherever it moved, scanning again first for what each step's wait let
    start.  The pids still alive after that."""
    for sig, wait in ((signal.SIGTERM, GRACE), (signal.SIGKILL, 2)):
        watch.scan()
        if process.poll() is None:
            try:
                os.killpg(process.pid, sig)
            except ProcessLookupError:
                pass
        for pid in watch.alive():
            try:
                os.kill(pid, sig)
            except ProcessLookupError:
                pass
        deadline = time.time() + wait
        while time.time() < deadline and (process.poll() is None or watch.alive()):
            time.sleep(.5)
    process.wait()
    return watch.alive()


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
            finally:
                peak = watch.stop()
                leftovers = end_group(process, watch)
        figures = transcript.parse(stream.read_text(errors='replace').splitlines())
        events = server.take()
        problem = arm.offered_problem(figures.pop('offered'))
        status, why = scoring.classify(task, figures, events, timed_out, settings['timeout'], problem,
                                       process.returncode)
        kept = sorted(str(f.relative_to(directory)) for f in directory.rglob(BROWSER_TEMP + '*'))
        return {'arm': arm.name, 'model': model, 'task': task['id'], 'status': status, 'why': why,
                'wall': round(wall, 2), 'load': round(peak, 2), 'events': len(events), 'tools_problem': problem,
                'processes': sorted(watch.seen), 'violations': sorted(watch.violations),
                'leftovers': [f'{pid} {comm(pid)}' for pid in leftovers], 'browser_temp_files': kept, **figures}
    finally:
        shutil.rmtree(directory, ignore_errors=True)


# Names of what a browser or its MCP server leaves behind when not ended
# cleanly: in /tmp, in ~/.cache and as downloads.
# Chromium's temporary files (base::CreateTemporaryFile) are named
# BROWSER_TEMP*.  The user's own Chromium-family browser writes them to /tmp
# (notification thumbnails and icons), so in /tmp they cannot be told from
# a leak and are not counted; a session's Chromium writes them to its
# private TMPDIR, where each session lists them (`browser_temp_files').
# Chromium's other /tmp entries (its org.chromium.Chromium.* socket
# directories, profiles) still count: they show a browser outside its TMPDIR.
BROWSER_TEMP = '.org.chromium.Chromium.'
LEAK_PATTERNS = ('chrom', 'playwright', 'puppeteer', 'devtools', 'agentbench', 'scoped_dir', 'cef',
                 'url_fetcher')


def snapshot():
    """The entries a leak would add: /tmp and ~/.cache matching
    LEAK_PATTERNS, and ~/Downloads."""
    entries = set()
    for base, every in ((Path('/tmp'), False), (Path.home() / '.cache', False), (Path.home() / 'Downloads', True)):
        try:
            names = os.listdir(base)
        except OSError:
            continue
        entries |= {str(base / n) for n in names if every or (any(p in n.lower() for p in LEAK_PATTERNS)
                                                             and not n.startswith(BROWSER_TEMP))}
    return entries


def leaks(before):
    """What appeared since BEFORE (a `snapshot'), less this harness's own
    cache: chromium, playwright and similar entries, and new downloads."""
    own = str(Path.home() / '.cache' / 'romacs-agentbench')
    return sorted(e for e in snapshot() - before if e != own)
