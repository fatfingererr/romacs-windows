"""The scoreboard's transcript row: a stored agent session's chat opened in
a private Romacs, from the open to its last turn drawn and the evaluator
free (a 10 ms timer that runs only then sees it), with the usage log's
`main' record of the open.

The fixture is agent_fixture.py's, one session: a Claude Code session's
harness log of the size asked, generated, never a user's, and the store
beta's supervisor and installer step made of it.  Its last reply is MARK,
which the timer looks for.  `kept' opens a copy with the persisted folded
state a first load wrote.
"""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

import agent_fixture
import harness_logs
import parity_live
import restart_live

MARK = 'scoreboard-last-turn'
STREAM_MARK = 'scoreboard-live-stream-done'
LIVE_STEPS = 6
# The probe's init (restart_live.py's): it loads parity_probe.el, which
# answers `Engine.ask', and says the session is up (`alive').
INIT = restart_live.INIT.format(extra='', probe=parity_live.lisp_string(str(parity_live.PROBE)))
SESSION = agent_fixture.romacs_id(0)

LIVE_HARNESS = '''import json, sys
stream_path, sid, cwd = sys.argv[1], sys.argv[2], sys.argv[3]
with open(stream_path) as f:
    turns = [json.loads(line) for line in f if line.strip()]
print(json.dumps({'type': 'system', 'subtype': 'init', 'session_id': sid,
                  'cwd': cwd, 'model': 'claude-test', 'tools': []}), flush=True)
it = iter(turns)
for line in sys.stdin:
    if not line.strip():
        continue
    msg = json.loads(line)
    if msg.get('type') == 'control_request':
        req_id = msg.get('request_id')
        if req_id:
            print(json.dumps({'type': 'control_response',
                              'response': {'subtype': 'success', 'request_id': req_id, 'response': {}}}),
                  flush=True)
        continue
    if msg.get('type') != 'user':
        continue
    turn = next(it, None)
    if turn is None:
        break
    for out in turn['lines']:
        sys.stdout.write(out + '\\n')
    sys.stdout.flush()
'''


def ensure(cache, megabytes, host, staged):
    """{name: fixture HOME}: the largest transcript's and a new chat's (one
    turn), made into CACHE once."""
    env_for = lambda home: agent_fixture.env_for_home(staged, home)
    return {name: agent_fixture.ensure(cache / str(size), host, staged, env_for, [size], 1, {'claude': 1},
                                       mark=MARK)
            for name, size in (('new chat', 0), (f'{megabytes} MB', megabytes))}


def staged_env(staged, env, log):
    """ENV for the staged installation STAGED, logging usage to LOG."""
    runtime = staged.parent
    env.update(ROMACS_RUNTIME_ROOT=str(runtime), ROMACS_LISP_DIR=str(runtime / 'lisp'), ROMACS_COMPILED_LISP='on',
               ROMACS_USAGE_LOG=str(log))
    return env


def install(fixture, home):
    """FIXTURE's harness logs and agents' store copied into HOME: the
    session's directory."""
    agents = home / '.local/state/romacs/agents'
    agents.parent.mkdir(parents=True, exist_ok=True)
    for source, target in ((fixture / '.claude', home / '.claude'), (fixture / '.local/state/romacs/agents', agents)):
        subprocess.run(['cp', '-a', '--reflink=auto', str(source), str(target)], check=True, timeout=600)
    return agents / SESSION


OPEN = '''(progn (require 'romacs-agent) (require 'romacs-agent-kept)
  (defvar scoreboard--done nil) (defvar scoreboard--timer nil) (defvar scoreboard--bytes 0)
  (setq scoreboard--done nil scoreboard--bytes 0)
  (when (fboundp 'romacs--harness-log-fill)
    (advice-add 'romacs--harness-log-fill :filter-return
                (lambda (page)
                  (when (plist-get page :scanned)
                    (setq scoreboard--bytes (+ scoreboard--bytes (plist-get page :scanned))))
                  page)
                '((name . scoreboard--bytes))))
  (let ((t0 (float-time)))
    (romacs-agent--load {dir})
    (let ((chat (romacs-agent-show (gethash {id} romacs-agent--sessions) '(display-buffer-same-window))))
      (setq scoreboard--timer
            (run-with-timer 0 0.01
                            (lambda ()
                              (when (and (buffer-live-p chat)
                                         (with-current-buffer chat
                                           (save-excursion (goto-char (point-max)) (search-backward {mark} nil t))))
                                (setq scoreboard--done (- (float-time) t0))
                                (cancel-timer scoreboard--timer)))))))
  t)'''


def open_once(staged, fixture, regime, out, tools, cache, timeout=900):
    """One open of FIXTURE's chat in a fresh private Romacs (REGIME `cold':
    no kept state; `kept': the state a first open kept): {seconds, main,
    note}."""
    out.mkdir(parents=True, exist_ok=True)
    source = kept(staged, fixture, tools, cache) if regime == 'kept' else fixture
    base = cache / 'w'
    base.mkdir(exist_ok=True)
    root, home, env = parity_live.private_tree('romacs', base, tools)
    log = root / 'usage.jsonl'
    session = install(source, home)
    engine = parity_live.romacs_engine(str(staged), root, home, staged_env(staged, env, log), INIT, None, 120, tools)
    result = {'note': ''}
    try:
        engine.ask('(progn (romacs-usage-log-flush) t)')
        engine.ask(OPEN.format(dir=parity_live.lisp_string(str(session)), id=parity_live.lisp_string(SESSION),
                               mark=parity_live.lisp_string(MARK)), timeout)
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline and not (done := engine.ask('scoreboard--done')):
            time.sleep(.05)
        result['seconds'] = done or None
        result['bytes'] = engine.ask('scoreboard--bytes')
        if not done:
            result['note'] = f'last turn not drawn in {timeout} s'
        engine.ask('(progn (romacs-usage-log-note "scoreboard" :act "open") (romacs-usage-log-flush) t)')
    finally:
        engine.stop()
    records = [json.loads(line) for line in log.read_text().splitlines() if line.startswith('{')] if log.is_file() else []
    after = [i for i, r in enumerate(records) if r.get('kind') == 'scoreboard']
    result['main'] = next((r for r in records[after[-1]:] if r.get('kind') == 'main'), None) if after else None
    if log.is_file():
        shutil.copy(log, out / f'{fixture.parent.name}-{regime}-{root.name}.jsonl')
    shutil.rmtree(root, ignore_errors=True)
    return result


def kept(staged, fixture, tools, cache):
    """FIXTURE with the kept state a first open writes, made once beside it."""
    copy = fixture.parent / f'{fixture.name}-kept'
    if (copy / '.done').is_file():
        return copy
    base = cache / 'w'
    base.mkdir(exist_ok=True)
    root, home, env = parity_live.private_tree('romacs', base, tools)
    session = install(fixture, home)
    engine = parity_live.romacs_engine(str(staged), root, home, staged_env(staged, env, root / 'usage.jsonl'),
                                       INIT, None, 120, tools)
    try:
        engine.ask(f"(progn (require 'romacs-agent-kept) (romacs-agent--load {parity_live.lisp_string(str(session))}) t)", 900)
        sid = parity_live.lisp_string(SESSION)
        ready = f"(let ((session (gethash {sid} romacs-agent--sessions))) (and session (romacs-agent--kept-get session) t))"
        parity_live.wait(lambda: engine.ask(ready), 900, 'kept state', engine.process, .5)
    finally:
        engine.stop()
    if copy.exists():
        shutil.rmtree(copy)
    (copy / '.local/state/romacs').mkdir(parents=True)
    for source, target in ((home / '.claude', copy / '.claude'),
                           (home / '.local/state/romacs/agents', copy / '.local/state/romacs/agents')):
        subprocess.run(['cp', '-a', '--reflink=auto', str(source), str(target)], check=True, timeout=600)
    shutil.copy(fixture / '.done', copy / '.done')
    shutil.rmtree(root, ignore_errors=True)
    return copy


LIVE_OPEN = '''(progn (require 'romacs-agent) (require 'romacs-agent-kept)
  (defvar scoreboard--done nil) (defvar scoreboard--timer nil)
  (defvar scoreboard--bytes 0) (defvar scoreboard--chat nil)
  (setq scoreboard--done nil scoreboard--bytes 0 scoreboard--chat nil)
  (when (fboundp 'romacs--harness-log-fill)
    (advice-add 'romacs--harness-log-fill :filter-return
                (lambda (page)
                  (when (plist-get page :scanned)
                    (setq scoreboard--bytes (+ scoreboard--bytes (plist-get page :scanned))))
                  page)
                '((name . scoreboard--bytes))))
  (let ((t0 (float-time)))
    (romacs-agent--load {dir})
    (let* ((session (gethash {id} romacs-agent--sessions))
           (chat (romacs-agent-show session '(display-buffer-same-window))))
      (setq scoreboard--chat chat)
      (setq scoreboard--timer
            (run-with-timer 0 0.01
                            (lambda ()
                              (when (and (buffer-live-p chat)
                                         (romacs-agent-caught-up session)
                                         (eq (romacs-agent-state session) 'idle)
                                         (with-current-buffer chat
                                           (save-excursion (goto-char (point-max)) (search-backward {mark} nil t))))
                                (setq scoreboard--done (- (float-time) t0))
                                (cancel-timer scoreboard--timer)))))))
  t)'''

LIVE_STREAM = '''(progn
  (defvar scoreboard--stream-done nil) (defvar scoreboard--stream-timer nil)
  (setq scoreboard--stream-done nil)
  (let ((t0 (float-time))
        (session (gethash {id} romacs-agent--sessions))
        (chat scoreboard--chat))
    (romacs-agent-send session "run live turn")
    (setq scoreboard--stream-timer
          (run-with-timer 0 0.01
                          (lambda ()
                            (when (and (buffer-live-p chat)
                                       (eq (romacs-agent-state session) 'idle)
                                       (with-current-buffer chat
                                         (save-excursion (goto-char (point-max)) (search-backward {mark} nil t))))
                              (setq scoreboard--stream-done (- (float-time) t0))
                              (cancel-timer scoreboard--stream-timer))))))
  t)'''


def host_socket(env, sid):
    """Exact socket path `romacs-agent--host-socket' computes for SID under ENV."""
    digest = hashlib.sha256(sid.encode()).hexdigest()[:8]
    return Path(env['XDG_RUNTIME_DIR']) / 'romacs/agents' / f'{sid[:8]}-{digest}' / 'host.sock'


def write_live_stream(path, sid, cwd):
    """Write a deterministic streaming Claude turn ending with STREAM_MARK."""
    harness_logs.live_stream(path, sid, cwd, LIVE_STEPS, seed=0)
    turn = json.loads(path.read_text().splitlines()[0])
    mark_msg = json.dumps({
        'type': 'assistant', 'uuid': 'scoreboard-live-uuid', 'session_id': sid,
        'message': {'id': 'msg-scoreboard-live', 'role': 'assistant', 'model': 'claude-test',
                    'content': [{'type': 'text', 'text': STREAM_MARK}]},
    })
    turn['lines'].insert(-1, mark_msg)
    path.write_text(json.dumps(turn) + '\n')
    return len(turn['lines'])


def act_main(records, act):
    """The `main' record written immediately after scoreboard note ACT, or None."""
    idxs = [i for i, r in enumerate(records) if r.get('kind') == 'scoreboard' and r.get('act') == act]
    return next((r for r in records[idxs[-1]:] if r.get('kind') == 'main'), None) if idxs else None


def live_once(staged, fixture, host, out, tools, cache, timeout=900):
    """One live-ring open + attached streaming turn on FIXTURE in a fresh private
    Romacs: {open: {seconds, bytes, main, note}, stream: {seconds, records, main, note}}."""
    out.mkdir(parents=True, exist_ok=True)
    base = cache / 'w'
    base.mkdir(exist_ok=True)
    root, home, env = parity_live.private_tree('romacs', base, tools)
    # Keep Unix socket paths well under Linux's 108-byte sun_path limit.
    rt_base = os.environ.get('XDG_RUNTIME_DIR') or '/tmp'
    rt_dir = Path(tempfile.mkdtemp(prefix='rl-', dir=rt_base))
    rt_dir.chmod(0o700)
    env['XDG_RUNTIME_DIR'] = str(rt_dir)
    log = root / 'usage.jsonl'
    session = install(fixture, home)
    manifest_path = session / 'manifest.json'
    manifest = json.loads(manifest_path.read_text())
    native = manifest.get('harnessSession') or SESSION
    # Keep cwd existing in the private tree so `romacs-agent-send' does not rehome.
    cwd = str(root / 'work')
    manifest['cwd'] = cwd
    manifest_path.write_text(json.dumps(manifest))
    claude_log = next((home / '.claude/projects').glob(f'*/{native}.jsonl'))
    journal_path = session / 'journal.jsonl'
    journal_before = journal_path.stat().st_size if journal_path.exists() else None
    sock = host_socket(env, SESSION)
    sock.parent.mkdir(parents=True, exist_ok=True)
    stream_file = root / 'live-stream.jsonl'
    stream_lines = write_live_stream(stream_file, native, cwd)
    harness_py = root / 'live_harness.py'
    harness_py.write_text(LIVE_HARNESS)
    host_err = root / 'host.stderr'
    host_proc = subprocess.Popen(
        [str(host), '--dir', str(session), '--socket', str(sock),
         '--note', json.dumps({'type': 'run', 'harness': 'claude', 'provider': 'claude'}),
         '--ring', '--log', str(claude_log), '--seq-floor', '1000000',
         '--', sys.executable, str(harness_py), str(stream_file), native, cwd],
        stdout=subprocess.DEVNULL, stderr=host_err.open('w'), env=env)
    open_res, stream_res = {'note': ''}, {'note': '', 'records': stream_lines}
    engine = None
    try:
        parity_live.wait(lambda: sock.exists() and (session / 'status.json').is_file(),
                         30, 'live ring host socket', host_proc, .05)
        engine = parity_live.romacs_engine(str(staged), root, home, staged_env(staged, env, log), INIT, None, 120, tools)
        engine.ask('(progn (romacs-usage-log-flush) t)')
        engine.ask(LIVE_OPEN.format(dir=parity_live.lisp_string(str(session)), id=parity_live.lisp_string(SESSION),
                                    mark=parity_live.lisp_string(MARK)), timeout)
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline and not (done := engine.ask('scoreboard--done')):
            time.sleep(.05)
        open_res['seconds'] = done or None
        open_res['bytes'] = engine.ask('scoreboard--bytes')
        if not done:
            open_res['note'] = f'live open not drawn in {timeout} s'
        engine.ask('(progn (romacs-usage-log-note "scoreboard" :act "live-open") (romacs-usage-log-flush) t)')

        if done:
            engine.ask(LIVE_STREAM.format(id=parity_live.lisp_string(SESSION),
                                          mark=parity_live.lisp_string(STREAM_MARK)), timeout)
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline and not (sdone := engine.ask('scoreboard--stream-done')):
                time.sleep(.05)
            stream_res['seconds'] = sdone or None
            if not sdone:
                stream_res['note'] = f'live stream not finished in {timeout} s'
            journal_after = journal_path.stat().st_size if journal_path.exists() else None
            if journal_after != journal_before:
                stream_res['note'] = (stream_res['note'] + '; journal.jsonl grew').strip('; ')
            engine.ask('(progn (romacs-usage-log-note "scoreboard" :act "live-stream") (romacs-usage-log-flush) t)')
    finally:
        if engine is not None:
            engine.stop()
        if host_proc.poll() is None:
            host_proc.terminate()
            try:
                host_proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                host_proc.kill()
        shutil.rmtree(rt_dir, ignore_errors=True)
    records = [json.loads(line) for line in log.read_text().splitlines() if line.startswith('{')] if log.is_file() else []
    open_res['main'] = act_main(records, 'live-open')
    stream_res['main'] = act_main(records, 'live-stream')
    if log.is_file():
        shutil.copy(log, out / f'{fixture.parent.name}-live-{root.name}.jsonl')
    shutil.rmtree(root, ignore_errors=True)
    return {'open': open_res, 'stream': stream_res}
