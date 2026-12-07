#!/usr/bin/env python3
"""Browser tools for agents, side by side: the Romacs browser_* tools
against Playwright MCP and Chrome DevTools MCP, on one task set.

Each task runs as its own `claude -p' session per arm, model and run,
with built-in tools off, only that arm's MCP server, one generic system
prompt that names no tool, and the task's answer schema as structured
output (`--json-schema').  The answer is graded by the task's checks.
Arms take turns (round robin, rotated per task and run); each session
waits for the load to be at most --max-load, and a wall time measured
above it is refused.  Results go to OUT/<lisp commit>/<UTC time>/ as
results.json and table.md, with each session's transcript.

usage: agentbench.py [--tasks DIR] [--arms romacs,playwright,chrome-devtools]
                     [--models claude-opus-5-5,...] [--runs 3] [--only ID,...]
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time

HERE = Path(__file__).resolve().parent
if str(HERE) not in sys.path:
    sys.path.insert(0, str(HERE))
REPO = HERE.parents[3]

import arms as arms_lib  # noqa: E402
from fixture_server import FixtureServer  # noqa: E402
import report  # noqa: E402
import tasks_lib  # noqa: E402
import transcript  # noqa: E402

SYSTEM = ('You are an agent doing one web task with the browser tools you have; they are your only tools. '
          'Stay read-only on the web except where the task asks otherwise: no logging in, no posting. '
          'Use as few tool calls as you need. When you are done, give your answer as the structured output; '
          'if you could not do the task, say so in the answer rather than guessing.')
ARMS = ('romacs', 'playwright', 'chrome-devtools')
WORK = Path(os.environ.get('ROMACS_AGENTBENCH_WORK', '~/.cache/romacs-agentbench/work')).expanduser()


def load():
    return float(Path('/proc/loadavg').read_text().split()[0])


def wait_for_load(max_load, seconds=600):
    """Wait until the load is at most MAX_LOAD: the load then."""
    deadline = time.time() + seconds
    while (now := load()) > max_load:
        if time.time() > deadline:
            raise SystemExit(f'agentbench: load {now:.1f} stayed above {max_load} for {seconds}s; refused')
        print(f'  load {now:.1f} > {max_load}, waiting', flush=True)
        time.sleep(15)
    return now


class Peak:
    """The highest load over a session, sampled every 2 s."""

    def __init__(self):
        self.peak, self.done = load(), threading.Event()
        threading.Thread(target=self.sample, daemon=True).start()

    def sample(self):
        while not self.done.wait(2):
            self.peak = max(self.peak, load())

    def stop(self):
        self.done.set()
        return max(self.peak, load())


def claude_argv(model, config, schema, arm):
    argv = ['claude', '-p', '--model', model, '--output-format', 'stream-json', '--verbose',
            '--tools', '', '--strict-mcp-config', '--mcp-config', str(config), '--setting-sources', '',
            '--no-session-persistence', '--system-prompt', SYSTEM, '--json-schema', json.dumps(schema),
            '--allowedTools', *arm.allowed()]
    if arm.denied():
        argv += ['--disallowedTools', *arm.denied()]
    return argv


def session(arm, model, task, server, fixtures, timeout, stream):
    """One claude -p session of TASK on ARM: its record.  It runs in a new
    directory under the system's temporary one, which every arm may read
    files from, holding a copy of the FIXTURES (a file to upload)."""
    directory = Path(tempfile.mkdtemp(prefix='agentbench-'))
    try:
        shutil.copytree(fixtures, directory / 'fixtures')
        server.meta_dir = str(directory / 'fixtures')
        return run_session(arm, model, task, server, timeout, directory, stream)
    finally:
        shutil.rmtree(directory, ignore_errors=True)


def run_session(arm, model, task, server, timeout, directory, stream):
    config = directory / 'mcp.json'
    config.write_text(json.dumps(arm.session(directory)))
    env = arms_lib.headless_env()
    server.take()
    peak = Peak()
    started = time.time()
    with stream.open('w') as out:
        process = subprocess.Popen(claude_argv(model, config, task['answer'], arm), cwd=directory, env=env,
                                   stdin=subprocess.PIPE, stdout=out, stderr=subprocess.STDOUT,
                                   text=True, start_new_session=True)
        process.stdin.write(tasks_lib.prompt(task, server.base))
        process.stdin.close()
        try:
            process.wait(timeout)
            timed_out = False
        except subprocess.TimeoutExpired:
            timed_out = True
        try:
            os.killpg(process.pid, signal.SIGKILL)  # its MCP server and browser too
        except ProcessLookupError:
            pass
        process.wait()
    wall = time.time() - started
    figures = transcript.parse(stream.read_text(errors='replace').splitlines())
    events = server.take()
    passed, why = tasks_lib.grade(task, figures['answer'], events)
    if timed_out:
        status, why = 'timeout', f'over {timeout}s'
    elif passed:
        status = 'ok'
    elif not figures['ended'] or figures['is_error']:
        status, why = 'error', f'exit {process.returncode}; {why}'
    elif figures['answer'] is None:
        status = 'no-answer'
    else:
        status = 'wrong'
    problem = arm.offered_problem(figures.pop('offered'))
    return {'arm': arm.name, 'model': model, 'task': task['id'], 'category': task.get('category'),
            'status': status, 'why': why, 'wall': round(wall, 2), 'load': round(peak.stop(), 2),
            'events': len(events), 'tools_problem': problem, **figures}


def parse_args(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument('--tasks', default=str(HERE / 'tasks'), help='task set directory (tasks.json, fixtures/)')
    p.add_argument('--only', help='task ids, comma separated')
    p.add_argument('--limit', type=int, help='the first N tasks')
    p.add_argument('--arms', default=','.join(ARMS))
    p.add_argument('--models', default='claude-opus-5-5')
    p.add_argument('--runs', type=int, default=3)
    p.add_argument('--timeout', type=int, default=300, help='seconds per session')
    p.add_argument('--max-load', type=float, default=8.0)
    p.add_argument('--romacs', default=os.path.expanduser('~/.local/state/romacs/current/bin/romacs'),
                   help='the Romacs launcher (its build.json beside bin/)')
    p.add_argument('--lisp', default=str(REPO / 'lisp'), help='the Lisp tree the Romacs arm loads')
    p.add_argument('--out', default=os.environ.get('ROMACS_AGENTBENCH_OUT', '~/.cache/claude-scratch/agentbench'))
    return p.parse_args(argv)


def main(argv=None):
    args = parse_args(argv)
    tasks = tasks_lib.load(args.tasks)
    if args.only:
        wanted = args.only.split(',')
        tasks = [t for t in tasks if t['id'] in wanted]
    if args.limit:
        tasks = tasks[:args.limit]
    if not tasks:
        raise SystemExit('agentbench: no tasks')
    models = args.models.split(',')
    wait_for_load(args.max_load)
    WORK.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix='ab-', dir=WORK))
    fixtures = Path(args.tasks).resolve() / 'fixtures'
    server = FixtureServer(fixtures)
    arms = arms_lib.make(args.arms.split(','), args.romacs, args.lisp)
    try:
        for arm in arms:
            print(f'agentbench: starting {arm.name}', flush=True)
            arm.start(server.base, work)
        romacs = next((a for a in arms if a.name == 'romacs'), None)
        commit = romacs.version['lisp_commit'] if romacs else arms_lib.git(REPO, 'rev-parse', 'HEAD')
        run_dir = Path(args.out).expanduser() / commit[:12] / time.strftime('%Y%m%dT%H%M%SZ', time.gmtime())
        (run_dir / 'transcripts').mkdir(parents=True)
        meta = {'commit': commit, 'tasks_dir': str(Path(args.tasks).resolve()),
                'tasks_sha': arms_lib.git(args.tasks, 'log', '-1', '--format=%H', '--', '.') or None,
                'tasks': [t['id'] for t in tasks], 'models': models, 'runs': args.runs, 'timeout': args.timeout,
                'max_load': args.max_load, 'system_prompt': SYSTEM, 'claude': claude_version(),
                'arms': {a.name: a.meta() for a in arms}, 'started': time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())}
        print(f'agentbench {commit[:12]}: {len(tasks)} tasks x {len(arms)} arms x {len(models)} models x {args.runs} '
              f'runs -> {run_dir}', flush=True)
        sessions = []
        for run in range(args.runs):
            for index, task in enumerate(tasks):
                for model in models:
                    turn = (run + index) % len(arms)
                    for arm in arms[turn:] + arms[:turn]:
                        wait_for_load(args.max_load)
                        arm.reset()
                        name = f'{run}-{task["id"]}-{model}-{arm.name}'
                        try:
                            record = session(arm, model, task, server, fixtures, args.timeout,
                                             run_dir / 'transcripts' / f'{name}.jsonl')
                        finally:
                            arm.end()
                        record['run'] = run
                        sessions.append(record)
                        print(f'  {name}: {record["status"]} {record["calls"]} calls {record["wall"]:.0f}s'
                              f'{"" if record["status"] == "ok" else " - " + record["why"][:160]}'
                              f'{" TOOLS: " + record["tools_problem"] if record["tools_problem"] else ""}', flush=True)
                        write(run_dir, meta, sessions)
        meta['finished'] = time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())
        write(run_dir, meta, sessions)
        print(report.full(json.loads((run_dir / 'results.json').read_text())))
        print(f'agentbench: {run_dir}')
    finally:
        for arm in arms:
            arm.close()
        server.close()
        shutil.rmtree(work, ignore_errors=True)


def claude_version():
    return subprocess.run(['claude', '--version'], capture_output=True, text=True).stdout.strip()


def write(run_dir, meta, sessions):
    data = {'meta': meta, 'sessions': sessions}
    (run_dir / 'results.json').write_text(json.dumps(data, indent=1))
    (run_dir / 'table.md').write_text(report.full(data))


if __name__ == '__main__':
    main()
