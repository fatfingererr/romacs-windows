"""The scoreboard's agent-board row: opening the agent board (`romacs-agents')
on a synthetic 250-session and 2,500-session store on btrfs, cold and warm,
with the usage log's `main' record of the first paint.

The fixture is generated on disk (never a user's store): ~70% Claude ring
sessions (`manifest.json' + `status.json' + `host.json'), ~20% Codex and
~10% agy sessions (`manifest.json' + `journal.jsonl'), ~30% delegated
children, older 50% settled, spread across 15 projects, plus a matching
`sessions.sqlite' (schema v7) so the pre-reader SQLite baseline measures the
exact same dataset.

Cold runs call `os.posix_fadvise(..., POSIX_FADV_DONTNEED)' on every file in
the fixture right before `(romacs-agents)' so file data pages are read from
btrfs; warm runs prime the file cache first while still launching a fresh
Romacs with empty in-memory caches.
"""
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import time

import parity_live
import restart_live
import transcript_fixture

COUNTS = (250, 2500)
PROFILES = (('ring', 250), ('ring', 2500), ('legacy', 2500))
PROJECTS = 15
BASE_TIME = 1700000000.0
SCHEMA_VERSION = 7
FIXTURE_VERSION = 4
INIT = restart_live.INIT.format(extra='', probe=parity_live.lisp_string(str(parity_live.PROBE)))

SCHEMA = (
    '''create table if not exists sessions (
         id text primary key, dir text not null, harness text, provider text, model text,
         title text, cwd text, parent text, state text, last_time real, cost real, transcript text,
         input_seq integer, done_seq integer, seen_seq integer, settled_seq integer,
         attention integer, effort text, plan integer, permission_mode text, context_used integer,
         context_window integer, resume_time real, seq integer, request text, failed integer,
         plan_offer integer)''',
    'create index if not exists sessions_state on sessions (state)',
    'create index if not exists sessions_recent on sessions (last_time desc)',
    '''create index if not exists sessions_attention on sessions (id, state, attention, plan_offer)
         where state in ('starting', 'running', 'waiting-approval') or attention = 1 or plan_offer is not null''',
    '''create index if not exists sessions_recent_roots on sessions (parent, last_time desc, id desc, settled_seq)
         where settled_seq is null or settled_seq != -1''',
    'create index if not exists sessions_recent_parent on sessions (parent, last_time desc, id desc)',
    'create index if not exists sessions_cwd on sessions (cwd)',
    'create index if not exists sessions_parent on sessions (parent, request)',
    'create table if not exists board_folds (project text primary key)',
    '''create table if not exists queued (session text not null, id text not null,
         position real not null, item text not null, primary key (session, id))''',
    '''create table if not exists commands (key text primary key, digest text not null,
         outcome text not null, at real not null)''',
    'create index if not exists commands_at on commands (at)',
    '''create table if not exists events (
         session text not null, seq integer not null, t real, kind text, record text not null)''',
    'create index if not exists events_seq on events (session, seq)',
    'create index if not exists events_kind on events (session, kind, seq)',
    'create table if not exists imported (session text primary key, at real) without rowid',
    '''create table if not exists turns (
         session text not null, first_seq integer not null, last_seq integer, t real,
         prompt text, reply text, tools text, cost real, fold text, items text, images text,
         messages text, duration real, primary key (session, first_seq)) without rowid''',
    '''create table if not exists transcripts (
         path text primary key, harness text, provider text, config_dir text, id text,
         cwd text, title text, size integer, mtime real) without rowid''',
)

PADDING = 'x' * 560


def session_id(index):
    return f'{index:08x}-b0a7-4000-8000-{index:012x}'


def session_spec(index, count, profile='ring'):
    mod = index % 10
    if profile == 'ring':
        harness = 'claude'
    elif profile == 'legacy':
        harness = 'codex' if mod < 7 else 'agy'
    else:
        harness = 'claude' if mod < 7 else ('codex' if mod < 9 else 'agy')
    model = {'claude': 'claude-sonnet-4-6', 'codex': 'gpt-5.4', 'agy': 'gemini-2.5-pro'}[harness]
    parent = session_id(index - 1) if index > 0 and mod in (3, 6, 9) else None
    settled = -1 if index < count // 2 else None
    state = 'ended' if (index % 5 == 0) else 'idle'
    mtime = BASE_TIME + index * 60.0
    return {
        'id': session_id(index),
        'harness': harness,
        'provider': harness,
        'model': model,
        'title': f'Session {index:04d} ({harness}) work item',
        'cwd': f'/work/proj-{index % PROJECTS:02d}',
        'parent': parent,
        'settled': settled,
        'state': state,
        'mtime': mtime,
        'ring': profile == 'ring' or (profile == 'mixed' and harness == 'claude'),
    }


def write_session_files(agents_dir, spec):
    sdir = agents_dir / spec['id']
    sdir.mkdir(parents=True, exist_ok=True)
    options = {'model': spec['model'], 'effort': 'medium', 'plan': False}
    if spec['parent']:
        options['parent'] = spec['parent']
        options['role'] = 'worker'
    manifest = {
        'id': spec['id'],
        'harness': spec['harness'],
        'provider': spec['provider'],
        'configDir': None,
        'cwd': spec['cwd'],
        'title': spec['title'],
        'created': spec['mtime'] - 30.0,
        'options': options,
        'seenSeq': 4,
        'settledSeq': spec['settled'],
        'segments': [{'index': 0, 'nativeId': spec['id'], 'note': PADDING}],
    }
    mpath = sdir / 'manifest.json'
    mpath.write_text(json.dumps(manifest) + '\n')
    os.utime(mpath, (spec['mtime'], spec['mtime']))
    if spec['ring']:
        host_state = 'exited' if spec['state'] == 'ended' else 'idle'
        host_run = f"1-{spec['id'][:8]}"
        status = {
            'state': host_state,
            'harness': spec['harness'],
            'hostRun': host_run,
            'seq': 4,
            'seqReserved': 64,
            'turnSeq': 4,
            'doneSeq': 4,
            'attention': 0,
            'asksBytes': 0,
            'failed': None,
            'exitCode': 0 if host_state == 'exited' else None,
            'updated': spec['mtime'],
        }
        spath = sdir / 'status.json'
        spath.write_text(json.dumps(status) + '\n')
        os.utime(spath, (spec['mtime'], spec['mtime']))
        hpath = sdir / 'host.json'
        hpath.write_text(json.dumps({'ring': True, 'hostRun': host_run}) + '\n')
        os.utime(hpath, (spec['mtime'], spec['mtime']))
    else:
        jpath = sdir / 'journal.jsonl'
        jpath.write_text(json.dumps({'seq': 4, 't': spec['mtime'], 'kind': 'meta'}) + '\n')
        os.utime(jpath, (spec['mtime'], spec['mtime']))
    return sdir


def populate_sqlite(agents_dir, rows):
    db_path = agents_dir / 'sessions.sqlite'
    conn = sqlite3.connect(str(db_path))
    try:
        conn.execute('pragma journal_mode = wal')
        for stmt in SCHEMA:
            conn.execute(stmt)
        conn.executemany(
            '''insert into sessions (
                 id, dir, harness, provider, model, title, cwd, parent, state,
                 last_time, cost, transcript, input_seq, done_seq, seen_seq,
                 settled_seq, attention, effort, plan, permission_mode,
                 context_used, context_window, resume_time, seq, request,
                 failed, plan_offer)
               values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)''',
            rows,
        )
        conn.execute(f'pragma user_version = {SCHEMA_VERSION}')
        conn.commit()
        conn.execute('pragma wal_checkpoint(truncate)')
    finally:
        conn.close()
    return db_path.stat().st_size


def build_fixture(target, count, profile='ring'):
    tmp = target.with_name(target.name + '.tmp')
    if tmp.exists():
        shutil.rmtree(tmp)
    agents = tmp / '.local/state/romacs/agents'
    marks = agents / 'marks'
    marks.mkdir(parents=True)
    (marks / '.complete').write_text('')
    rows = []
    counts = {'claude': 0, 'codex': 0, 'agy': 0, 'children': 0, 'settled': 0}
    for i in range(count):
        spec = session_spec(i, count, profile)
        sdir = write_session_files(agents, spec)
        counts[spec['harness']] += 1
        if spec['parent']:
            counts['children'] += 1
        if spec['settled'] is not None:
            counts['settled'] += 1
        rows.append((
            spec['id'], str(sdir), spec['harness'], spec['provider'], spec['model'],
            spec['title'], spec['cwd'], spec['parent'], spec['state'],
            spec['mtime'], None, None, 4, 4, 4,
            spec['settled'], 0, 'medium', 0, None,
            None, None, None, 4, None,
            0, None,
        ))
    db_bytes = populate_sqlite(agents, rows)
    meta = {
        'version': FIXTURE_VERSION,
        'profile': profile,
        'count': count,
        'projects': PROJECTS,
        'harnesses': {k: counts[k] for k in ('claude', 'codex', 'agy')},
        'children': counts['children'],
        'settled': counts['settled'],
        'sqlite_bytes': db_bytes,
    }
    (tmp / '.done').write_text(json.dumps(meta, indent=1) + '\n')
    if target.exists():
        shutil.rmtree(target)
    tmp.rename(target)
    return target


def ensure(cache, profiles=PROFILES):
    """{label: fixture HOME}: all-ring (250, 2500) and all-legacy (2500) fixtures."""
    cache = Path(cache)
    cache.mkdir(parents=True, exist_ok=True)
    out = {}
    for profile, count in profiles:
        target = cache / f'{profile}-{count}'
        done = target / '.done'
        if not (done.is_file() and json.loads(done.read_text()).get('version') == FIXTURE_VERSION):
            build_fixture(target, count, profile)
        out[f'{count} {profile}'] = target
    return out


def install(fixture, home):
    """Copy FIXTURE's agents directory into HOME and rewrite SQLite dir paths."""
    src = fixture / '.local/state/romacs/agents'
    dst = home / '.local/state/romacs/agents'
    dst.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(['cp', '-a', '--reflink=auto', str(src), str(dst)], check=True, timeout=600)
    db_path = dst / 'sessions.sqlite'
    if db_path.is_file():
        conn = sqlite3.connect(str(db_path))
        try:
            conn.execute('update sessions set dir = replace(dir, ?, ?)', (str(src), str(dst)))
            conn.commit()
            conn.execute('pragma wal_checkpoint(truncate)')
        finally:
            conn.close()
    return dst


def drop_file_cache(root):
    """Evict data pages for every regular file under ROOT via posix_fadvise."""
    for dirpath, _dirnames, filenames in os.walk(root):
        for name in filenames:
            path = os.path.join(dirpath, name)
            try:
                fd = os.open(path, os.O_RDONLY)
            except OSError:
                continue
            try:
                os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
            finally:
                os.close(fd)


def warm_file_cache(root):
    """Read every regular file under ROOT into the OS page cache."""
    for dirpath, _dirnames, filenames in os.walk(root):
        for name in filenames:
            path = os.path.join(dirpath, name)
            try:
                with open(path, 'rb') as fh:
                    while fh.read(65536):
                        pass
            except OSError:
                continue


PREPARE = '''(progn
  (require 'romacs-agent-board)
  (setq romacs-agent-history--listing nil)
  (defvar scoreboard--sqlite-calls 0)
  (defvar scoreboard--scanned-files 0)
  (setq scoreboard--sqlite-calls 0 scoreboard--scanned-files 0)
  (when (fboundp 'sqlite-select)
    (advice-add 'sqlite-select :before
                (lambda (&rest _) (setq scoreboard--sqlite-calls (1+ scoreboard--sqlite-calls)))
                '((name . scoreboard--sqlite))))
  (when (fboundp 'romacs--agent-rows-one)
    (advice-add 'romacs--agent-rows-one :filter-return
                (lambda (res)
                  (when res
                    (setq scoreboard--scanned-files (1+ scoreboard--scanned-files)))
                  res)
                '((name . scoreboard--scanned))))
  (when (fboundp 'romacs--agent-rows-all)
    (advice-add 'romacs--agent-rows-all :filter-return
                (lambda (res)
                  (let ((rows (if (keywordp (car-safe res)) (plist-get res :rows) res)))
                    (when (listp rows)
                      (setq scoreboard--scanned-files (+ scoreboard--scanned-files (length rows)))))
                  res)
                '((name . scoreboard--scanned-all))))
  (romacs-usage-log-flush)
  t)'''

MEASURE = '''(let ((t0 (float-time)))
  (romacs-agents)
  (redisplay t)
  (let* ((elapsed (- (float-time) t0))
         (buf (get-buffer "*romacs-agents*"))
         (rows (if buf (with-current-buffer buf (length (romacs-list-shown-rows))) 0)))
    (romacs-usage-log-note "scoreboard" :act "board")
    (romacs-usage-log-flush)
    (list elapsed rows scoreboard--sqlite-calls scoreboard--scanned-files)))'''


def open_once(staged, fixture, regime, out, tools, cache, timeout=180):
    """Measure one board first paint (`romacs-agents') in a fresh private Romacs."""
    out.mkdir(parents=True, exist_ok=True)
    base = cache / 'w'
    base.mkdir(exist_ok=True)
    root, home, env = parity_live.private_tree('romacs', base, tools)
    log = root / 'usage.jsonl'
    agents = install(fixture, home)
    env = transcript_fixture.staged_env(staged, env, log)
    engine = parity_live.romacs_engine(str(staged), root, home, env, INIT, None, 120, tools)
    result = {'note': ''}
    try:
        engine.ask(PREPARE, timeout)
        if regime == 'cold':
            drop_file_cache(agents)
        else:
            warm_file_cache(agents)
        measured = engine.ask(MEASURE, timeout)
        if isinstance(measured, list) and len(measured) == 4:
            result['seconds'] = measured[0]
            result['rows'] = measured[1]
            result['sqlite_calls'] = measured[2]
            result['scanned_files'] = measured[3]
        else:
            result['note'] = f'unexpected measure result: {measured!r}'
    finally:
        engine.stop()
    records = [json.loads(line) for line in log.read_text().splitlines() if line.startswith('{')] if log.is_file() else []
    after = [i for i, r in enumerate(records) if r.get('kind') == 'scoreboard']
    result['main'] = next((r for r in records[after[-1]:] if r.get('kind') == 'main'), None) if after else None
    if log.is_file():
        shutil.copy(log, out / f'{fixture.name}-{regime}-{root.name}.jsonl')
    shutil.rmtree(root, ignore_errors=True)
    return result
