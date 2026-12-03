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
import json
import shutil
import subprocess
import time

import agent_fixture
import parity_live
import restart_live

MARK = 'scoreboard-last-turn'
# The probe's init (restart_live.py's): it loads parity_probe.el, which
# answers `Engine.ask', and says the session is up (`alive').
INIT = restart_live.INIT.format(extra='', probe=parity_live.lisp_string(str(parity_live.PROBE)))
SESSION = agent_fixture.romacs_id(0)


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
