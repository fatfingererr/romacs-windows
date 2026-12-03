"""The scoreboard's agent fixture: a heavy user's agent sessions, made
through beta's own paths from synthetic harness logs (harness_logs.py).

Each session with records is a harness log in its harness's own place
(~/.claude/projects/..., ~/.codex/sessions/...), and the Romacs session
that ran it: its directory, its manifest, and the journal its supervisor
wrote, written by the real supervisor (romacs-agent-host) as the harness
printed the session (replay_harness.py), what Romacs's driver for that
harness sends (a Claude prompt; Codex's startup and `turn/start's) sent
over the supervisor's socket as a server sends it.  The journals then move into the SQLite store through the
installer's own step (`romacs-agent-events-migrate-batch', tools/install.sh
`migrate_agents'), which also fills the sessions' rows, as a user's
install did.  The rest of the session directories hold a manifest alone.
A branch that reads the harness logs alone runs on the same logs.

The fixture is generated, never a user's transcript.  Its sizes (the
harness logs', the journals', the database's) are kept in its `.done'.
"""
import concurrent.futures
import json
import os
from pathlib import Path
import shutil
import socket
import statistics
import subprocess
import sys
import tempfile
import time

import harness_logs

HERE = Path(__file__).resolve().parent
REPLAY = HERE / 'replay_harness.py'


def romacs_id(i):
    return f'{i:08x}-b0a7-4000-8000-{i:012x}'


ARGV = {'claude': ['claude', '-p', '--output-format', 'stream-json', '--input-format', 'stream-json', '--verbose'],
        'codex': ['codex', 'app-server']}


def manifest(directory, rid, harness, cwd, socket_path, title, native=None):
    """Session RID's directory under DIRECTORY with its manifest, as
    `romacs-agent--manifest' writes one for a HARNESS session, and as its
    first run leaves it: NATIVE, the harness's own session, kept
    (`romacs-agent--apply-session-event').  The directory."""
    where = directory / rid
    where.mkdir(parents=True)
    (where / 'manifest.json').write_text(json.dumps({
        'id': rid, 'harness': harness, 'provider': harness, 'configDir': None, 'cwd': cwd, 'title': title,
        'titleAuto': False, 'imported': None, 'startHarness': None, 'harnessSession': native,
        'segments': [{'harness': harness, 'configDir': None, 'id': native}] if native else [],
        'created': 1.8e9,
        'argv': ARGV[harness], 'unit': None, 'options': {}, 'switch': None, 'seenSeq': None, 'settledSeq': None,
        'hostSocket': socket_path}))
    return where


def lines_of(connection):
    """The JSON lines CONNECTION sends, as they come."""
    buffered = b''
    while True:
        data = connection.recv(1 << 16)
        if not data:
            return
        buffered += data
        while b'\n' in buffered:
            line, buffered = buffered.split(b'\n', 1)
            if line.strip():
                yield json.loads(line)


def until(records, test):
    """The first of RECORDS' `out' values TEST accepts."""
    for record in records:
        out = record.get('out')
        if isinstance(out, dict) and test(out):
            return out
    raise RuntimeError('the harness ended first')


def claude_turns(send, records, prompts, made, where=None):
    """Each prompt as Romacs's Claude driver sends it, the next once the
    turn before has its result; records exact `{request, uuid}' in romacs.jsonl."""
    sid = made['id']
    rlog = (where / 'romacs.jsonl').open('a') if where is not None else None
    try:
        for n, prompt in enumerate(prompts):
            uuid = f'{sid}-u{n}'
            send({'type': 'user', 'uuid': uuid, 'romacsRequest': n + 1,
                  'message': {'role': 'user', 'content': prompt}})
            if rlog is not None:
                rlog.write(json.dumps({'type': 'sent', 'request': n + 1, 'uuid': uuid}, separators=(',', ':')) + '\n')
            until(records, lambda out: out.get('type') == 'result')
    finally:
        if rlog is not None:
            rlog.close()


def codex_turns(send, records, prompts, made, _where=None):
    """Codex's startup as Romacs's driver makes it (`initialize',
    `initialized', `thread/start'), then a `turn/start' a prompt, the next
    once the turn before completed; each request's id names its method
    (romacs-agent-codex.el)."""
    number = iter(range(1, 1 << 30))

    def ask(method, params):
        rid = f'{method}:{next(number)}'
        send({'id': rid, 'method': method, 'params': params})
        return rid
    rid = ask('initialize', {'clientInfo': {'name': 'romacs', 'title': 'Romacs', 'version': '31.0.50'},
                             'capabilities': {'experimentalApi': True, 'requestAttestation': False,
                                              'optOutNotificationMethods': ['turn/diff/updated']}})
    until(records, lambda out: out.get('id') == rid)
    send({'method': 'initialized'})
    rid = ask('thread/start', {'cwd': made['cwd'], 'developerInstructions': 'Romacs session.'})
    until(records, lambda out: out.get('id') == rid)
    for prompt in prompts:
        ask('turn/start', {'threadId': made['id'], 'summary': 'detailed',
                           'input': [{'type': 'text', 'text': prompt, 'text_elements': []}]})
        until(records, lambda out: out.get('method') == 'turn/completed')


DRIVERS = {'claude': claude_turns, 'codex': codex_turns}


def run_session(host, where, made, timeout=3600):
    """Run the session MADE (harness_logs.generate's) under the supervisor
    HOST in WHERE, replayed from its stream, sent what Romacs's driver for
    its harness sends, as a server does: the journal's size."""
    stream = made['stream']
    prompts = [row['prompt'] for row in map(json.loads, Path(stream).read_text().splitlines()) if 'prompt' in row]
    sockets = Path(tempfile.mkdtemp(prefix='sb-host-'))
    path = sockets / 's'
    with open(where / 'host.log', 'w') as log:
        process = subprocess.Popen([str(host), '--dir', str(where), '--socket', str(path), '--',
                                    sys.executable, str(REPLAY), str(stream)],
                                   stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
    try:
        deadline = time.monotonic() + 30
        while not path.exists():
            if process.poll() is not None or time.monotonic() > deadline:
                raise RuntimeError(f'{where.name}: the supervisor did not listen ({process.returncode})')
            time.sleep(.02)
        with socket.socket(socket.AF_UNIX) as connection:
            connection.connect(str(path))
            connection.settimeout(timeout)
            say = lambda value: connection.sendall((json.dumps(value) + '\n').encode())
            say({'attach': {'from': 1, 'steal': False}})
            DRIVERS[made['harness']](lambda line: say({'write': json.dumps(line)}), lines_of(connection), prompts, made, where)
        process.wait(timeout=60)
    finally:
        if process.poll() is None:
            process.kill()
            process.wait()
        shutil.rmtree(sockets, ignore_errors=True)
        (where / 'host.log').unlink(missing_ok=True)
    return (where / 'journal.jsonl').stat().st_size


def migrate(staged, env):
    """The installer's step: the journals into the SQLite store, the rows
    filled.  Its report.  It passes over what it has done, so one stopped
    midway goes on where it stopped when run again."""
    done = subprocess.run([str(staged), '--batch', '-l', 'romacs-agent', '-f', 'romacs-agent-events-migrate-batch'],
                          env=env, capture_output=True, text=True)
    if done.returncode != 0:
        raise RuntimeError(f'migrate: {done.returncode}: {done.stdout[-500:]}{done.stderr[-500:]}')
    return done.stdout


# Each harness's logs under a HOME.
LOGS = {'claude': '.claude/projects/*/*.jsonl', 'codex': '.codex/sessions/*/*/*/rollout-*.jsonl'}


def run(home, host, sizes, sessions, mix, jobs=8, mark=None):
    """The fixture's sessions in HOME: harness logs of SIZES, their
    harnesses in MIX's proportions, their turns sent through HOST, the
    supervisor (MARK, if given, each one's last reply); SESSIONS session
    directories in all, the rest a manifest alone, of MIX's harnesses too."""
    agents = home / '.local/state/romacs/agents'
    agents.mkdir(parents=True)
    streams = home.parent / f'{home.name}-streams'
    made = harness_logs.generate(home, sizes, mix, streams=streams, mark=mark)
    dirs = [manifest(agents, romacs_id(i), m['harness'], m['cwd'], str(agents / romacs_id(i) / 'host.sock'),
                     f'Session {i}', m['id'])
            for i, m in enumerate(made)]
    with concurrent.futures.ThreadPoolExecutor(jobs) as pool:
        list(pool.map(lambda pair: run_session(host, *pair), zip(dirs, made)))
    for i, harness in enumerate(harness_logs.harnesses(sessions, mix)[len(made):], len(made)):
        manifest(agents, romacs_id(i), harness, str(home / 'src' / 'project-0'), str(agents / romacs_id(i) / 'host.sock'),
                 f'Session {i}')
    shutil.rmtree(streams)


def measure(home, sessions, mix, report):
    """The fixture's sizes, read from HOME: its harness logs', its
    journals', its database's, and the migration's REPORT."""
    agents = home / '.local/state/romacs/agents'
    found = {harness: list(home.glob(LOGS[harness])) for harness in mix}
    logs = sorted(path.stat().st_size / 1e6 for paths in found.values() for path in paths)
    journals = sum(path.stat().st_size for path in agents.glob('*/journal.jsonl'))
    database = sum(p.stat().st_size for p in agents.glob('sessions.sqlite*')) / 1e6
    return {'sessions': sessions, 'with_records': len(logs),
            'by_harness': {h: len(paths) for h, paths in found.items()}, 'harness_logs_mb': round(sum(logs)),
            'harness_log_p50_mb': round(statistics.median(logs), 3), 'harness_log_p90_mb': round(logs[int(.9 * len(logs))], 2),
            'harness_log_max_mb': round(logs[-1], 1), 'journals_mb': round(journals / 1e6),
            'database_mb': round(database), 'migrate': report.strip().splitlines()[-3:]}


def ensure(cache, host, staged, env_for, sizes, sessions, mix, mark=None):
    """The fixture under CACHE, made once: its HOME, with `.done' holding
    its sizes (`measure').  Its sessions are run (`run') and marked `.ran',
    then migrated (`migrate'); a HOME marked `.ran' is migrated on from
    where it stopped, any other unfinished one made anew.  ENV_FOR gives
    the environment of a HOME."""
    home = cache / 'agent-home'
    if (home / '.done').is_file():
        return home
    if not (home / '.ran').is_file():
        if home.exists():
            shutil.rmtree(home)
        home.mkdir(parents=True)
        run(home, host, sizes, sessions, mix, mark=mark)
        (home / '.ran').touch()
    report = migrate(staged, env_for(home))
    (home / '.done').write_text(json.dumps(measure(home, sessions, mix, report), indent=1) + '\n')
    return home


def env_for_home(staged, home, base=None):
    """The environment a staged installation runs in under HOME."""
    env = dict(base or os.environ)
    runtime = staged.parent
    env.update(HOME=str(home), XDG_STATE_HOME=str(home / '.local/state'), XDG_CONFIG_HOME=str(home / '.config'),
               XDG_CACHE_HOME=str(home / '.cache'), XDG_DATA_HOME=str(home / '.local/share'),
               ROMACS_RUNTIME_ROOT=str(runtime), ROMACS_LISP_DIR=str(runtime / 'lisp'), ROMACS_COMPILED_LISP='on')
    env.pop('ROMACS_USAGE_LOG', None)
    return env
