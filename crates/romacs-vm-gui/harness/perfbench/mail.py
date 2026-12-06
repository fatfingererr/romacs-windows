"""Mail benchmark area: romacs-mail vs notmuch and loopback SMTP send UI block."""
import json
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import tempfile
import threading
import time

import common

MAIL_ROWS = [
    ('mail cold index', 'run'),
    ('mail incremental +100 index', 'run'),
    ('mail search tag:inbox', 'query'),
    ('mail search rare FTS', 'query'),
    ('mail search common FTS', 'query'),
    ('mail count tag:inbox', 'query'),
    ('mail show thread', 'query'),
    ('mail tag query', 'query'),
    ('mail smtp send UI block', 'send'),
]
DEFAULT_MESSAGES, DEFAULT_THREADS = 5000, 1000
QUICK_MESSAGES, QUICK_THREADS = 1000, 200
INCREMENTAL_MESSAGES, INCREMENTAL_THREADS = 100, 100
RARE_TOKEN = 'perfbenchunique77'
COMMON_TOKEN = 'perfbenchcommon'
SMTP_DELAY_SECONDS = 0.05
BASE_TIMESTAMP = 1767225600  # 2026-01-01T00:00:00Z
SENDERS = ('alice@example.org', 'bob@example.org', 'carol@example.org', 'dave@example.org')


def discover_binaries(romacs_bin, explicit_romacs_mail=None):
    """Return (notmuch_path, romacs_mail_path), either None when unavailable."""
    notmuch = shutil.which('notmuch')
    candidates = []
    if explicit_romacs_mail:
        candidates.append(Path(explicit_romacs_mail).expanduser())
    if romacs_bin:
        raw = Path(romacs_bin).expanduser()
        candidates.append(raw.resolve().with_name('romacs-mail'))
        candidates.append(raw.with_name('romacs-mail'))
    romacs_mail = next((str(p.resolve()) for p in candidates if p.is_file() and os.access(p, os.X_OK)), None)
    if romacs_mail is None:
        romacs_mail = shutil.which('romacs-mail')
    return notmuch, romacs_mail


def missing_reason(notmuch, romacs_mail):
    """Human-readable skip reason when either mail binary is missing, else None."""
    missing = [name for name, path in (('notmuch', notmuch), ('romacs-mail', romacs_mail)) if not path]
    if not missing:
        return None
    return f'mail skipped: missing {", ".join(missing)}'


def _rfc2822_date(unix_ts):
    return time.strftime('%a, %d %b %Y %H:%M:%S +0000', time.gmtime(unix_ts))


def _message_text(index, thread_id, messages_per_thread):
    sender = SENDERS[index % len(SENDERS)]
    recipient = SENDERS[(index + 1) % len(SENDERS)]
    pos_in_thread = index % messages_per_thread
    msg_id = f'<msg-{index:06d}@perfbench.local>'
    ts = BASE_TIMESTAMP + index * 60
    headers = [
        f'From: User {index % len(SENDERS)} <{sender}>',
        f'To: User {(index + 1) % len(SENDERS)} <{recipient}>',
        f'Subject: {"Re: " if pos_in_thread else ""}Perfbench topic thread {thread_id:04d}',
        f'Date: {_rfc2822_date(ts)}',
        f'Message-ID: {msg_id}',
    ]
    if pos_in_thread > 0:
        parent_id = f'<msg-{index - 1:06d}@perfbench.local>'
        root_id = f'<msg-{thread_id * messages_per_thread:06d}@perfbench.local>'
        headers.append(f'In-Reply-To: {parent_id}')
        headers.append(f'References: {root_id} {parent_id}' if root_id != parent_id else f'References: {root_id}')
    extra = []
    if index in (0, messages_per_thread, 2 * messages_per_thread):
        extra.append(RARE_TOKEN)
    if index % 5 == 0:
        extra.append(COMMON_TOKEN)
    body = (f'Perfbench synthetic message {index} in thread {thread_id}.\n'
            f'Keywords: topic{thread_id % 50} alpha{index % 23} {" ".join(extra)}\n'
            'Ordinary discussion paragraph covering indexing, full text search, and threading.\n')
    return '\n'.join(headers) + '\n\n' + body


def write_maildir_batch(maildir, count, threads, start_index=0):
    """Write COUNT deterministic RFC 5322 messages into MAILDIR/INBOX/cur."""
    cur = maildir / 'INBOX/cur'
    for sub in ('cur', 'new', 'tmp'):
        (maildir / 'INBOX' / sub).mkdir(parents=True, exist_ok=True)
    per_thread = max(1, count // max(1, threads))
    for offset in range(count):
        idx = start_index + offset
        tid = idx // per_thread
        flags = '' if idx % 4 == 0 else 'S'
        name = f'{BASE_TIMESTAMP + idx}.M{idx:06d}P1.perfbench:2,{flags}'
        (cur / name).write_text(_message_text(idx, tid, per_thread))


def path_bytes(path):
    """Total disk size in bytes of file or directory PATH (including SQLite sidecars)."""
    p = Path(path)
    if p.is_dir():
        return sum(f.stat().st_size for f in p.rglob('*') if f.is_file())
    total = p.stat().st_size if p.is_file() else 0
    for suffix in ('-wal', '-shm'):
        side = Path(f'{p}{suffix}')
        if side.is_file():
            total += side.stat().st_size
    return total


def format_mib(num_bytes):
    return f'{num_bytes / (1024 * 1024):.2f} MiB'


def _write_notmuch_config(cfg_path, maildir):
    cfg_path.write_text(
        f'[database]\npath={maildir}\n'
        '[user]\nname=Perfbench\nprimary_email=alice@example.org\n'
        '[new]\ntags=unread;inbox;\n'
        '[search]\nexclude_tags=\n'
    )


def _measure_cli(argv, env, cwd, runs, scratch, timeout=180):
    """Run ARGV under perf stat RUNS times; return (figures_dict, last_stdout)."""
    walls, instrs, last_out = [], [], ''
    for _ in range(runs):
        stat = scratch('.stat')
        try:
            out, wall, instr = common.run(argv, env, cwd, timeout, stat, check=True)
        finally:
            stat.unlink(missing_ok=True)
        walls.append(wall)
        instrs.append(instr)
        last_out = out
    return {'instructions': common.median(instrs), 'wall': common.median(walls), 'check': None}, last_out


def _parse_romacs_count(output):
    return int(json.loads(output.strip().splitlines()[-1])['count'])


def _parse_romacs_first_thread(output):
    rows = json.loads(output.strip().splitlines()[-1])
    if not rows:
        raise common.Refused('romacs-mail search returned no threads')
    return str(rows[0]['id'])


def _parse_notmuch_first_thread(output):
    rows = json.loads(output.strip())
    if not rows:
        raise common.Refused('notmuch search returned no threads')
    return rows[0]['thread']


def _norm_subject(text):
    return re.sub(r'^(?:re:\s*)+', '', (text or '').strip(), flags=re.I).strip()


def _norm_msg_id(text):
    return (text or '').strip().strip('<>').strip()


def _norm_body(text):
    return (text or '').replace('\r\n', '\n').replace('\r', '\n').strip()


def _flatten_notmuch_show(node, out):
    """Flatten notmuch show's nested thread forest into a flat list of message dicts."""
    if isinstance(node, dict):
        if 'id' in node and 'headers' in node:
            out.append(node)
    elif isinstance(node, list):
        for item in node:
            _flatten_notmuch_show(item, out)


def _notmuch_body_text(msg):
    """Extract concatenated text content from a notmuch show message dict."""
    parts = []

    def walk(node):
        if isinstance(node, dict):
            content = node.get('content')
            if isinstance(content, str):
                parts.append(content)
            elif isinstance(content, list):
                walk(content)
        elif isinstance(node, list):
            for item in node:
                walk(item)

    walk(msg.get('body'))
    return '\n'.join(parts)


def verify_index_parity(label, nm_msgs, nm_threads, rm_index_output, expected_msgs, expected_threads):
    """Verify both notmuch and romacs-mail indexed the exact expected message & thread counts."""
    lines = [line for line in rm_index_output.strip().splitlines() if line.strip().startswith('{')]
    if not lines:
        raise common.Refused(f'{label}: romacs-mail index produced no JSON summary')
    rm_data = json.loads(lines[-1])
    rm_msgs, rm_threads = int(rm_data.get('messages', -1)), int(rm_data.get('threads', -1))
    want = (expected_msgs, expected_threads)
    if (nm_msgs, nm_threads) != want or (rm_msgs, rm_threads) != want:
        raise common.Refused(
            f'{label}: index count mismatch: expected {want}, notmuch {(nm_msgs, nm_threads)}, '
            f'romacs-mail {(rm_msgs, rm_threads)}')
    return f'{expected_msgs}/{expected_threads}'


def verify_search_parity(label, nm_output, rm_output, expected_count):
    """Verify search row counts and normalized (subject, total) tuples match across engines."""
    nm_rows = json.loads(nm_output.strip() or '[]')
    rm_lines = [line for line in rm_output.strip().splitlines() if line.strip().startswith('[')]
    if not rm_lines:
        raise common.Refused(f'{label}: romacs-mail search produced no JSON array')
    rm_rows = json.loads(rm_lines[-1])
    if len(nm_rows) != expected_count or len(rm_rows) != expected_count:
        raise common.Refused(
            f'{label}: search row count mismatch: expected {expected_count}, '
            f'notmuch {len(nm_rows)}, romacs-mail {len(rm_rows)}')
    nm_pairs = [(_norm_subject(r.get('subject')), int(r.get('total', -1))) for r in nm_rows]
    rm_pairs = [(_norm_subject(r.get('subject')), int(r.get('total', -1))) for r in rm_rows]
    if any(not subj or total <= 0 for subj, total in nm_pairs + rm_pairs):
        raise common.Refused(f'{label}: empty subject or invalid thread total in search output')
    if nm_pairs != rm_pairs:
        raise common.Refused(
            f'{label}: search (subject, total) differ: notmuch {nm_pairs[:3]!r}, romacs-mail {rm_pairs[:3]!r}')
    return f'{expected_count} threads'


def verify_show_parity(nm_output, rm_output, expected_msgs=5, required_token=RARE_TOKEN):
    """Verify show thread output has exact message count, matching Message-IDs,
    matching normalized body text per Message-ID, and REQUIRED_TOKEN present."""
    nm_msgs = []
    _flatten_notmuch_show(json.loads(nm_output.strip() or '[]'), nm_msgs)
    rm_lines = [line for line in rm_output.strip().splitlines() if line.strip().startswith('{')]
    if not rm_lines:
        raise common.Refused('mail show thread: romacs-mail show produced no JSON object')
    rm_msgs = json.loads(rm_lines[-1]).get('messages') or []
    if len(nm_msgs) != expected_msgs or len(rm_msgs) != expected_msgs:
        raise common.Refused(
            f'mail show thread: message count mismatch: expected {expected_msgs}, '
            f'notmuch {len(nm_msgs)}, romacs-mail {len(rm_msgs)}')
    nm_by_id = {_norm_msg_id(m.get('id')): _norm_body(_notmuch_body_text(m)) for m in nm_msgs}
    rm_by_id = {_norm_msg_id(m.get('message_id')): _norm_body(m.get('body')) for m in rm_msgs}
    if len(nm_by_id) != expected_msgs or '' in nm_by_id or set(nm_by_id) != set(rm_by_id):
        raise common.Refused(
            f'mail show thread: Message-ID mismatch: notmuch {sorted(nm_by_id)!r}, romacs-mail {sorted(rm_by_id)!r}')
    if any(not b for b in nm_by_id.values()) or any(not b for b in rm_by_id.values()):
        raise common.Refused('mail show thread: empty message body in show output')
    for mid in sorted(nm_by_id):
        if nm_by_id[mid] != rm_by_id[mid]:
            raise common.Refused(
                f'mail show thread: body mismatch for {mid}: notmuch {nm_by_id[mid][:60]!r}, '
                f'romacs-mail {rm_by_id[mid][:60]!r}')
    if required_token and not any(required_token in b for b in nm_by_id.values()):
        raise common.Refused(f'mail show thread: missing {required_token!r} in thread body')
    return f'{expected_msgs} msgs'


def verify_tag_parity(label, before_inbox, before_archived, after_inbox, after_archived,
                      restored_inbox, restored_archived):
    """Verify -inbox +archived and +inbox -archived tag mutations took effect identically."""
    if before_archived != 0:
        raise common.Refused(f'{label}: expected 0 archived threads initially, got {before_archived}')
    if after_archived != 1 or after_inbox != before_inbox - 1:
        raise common.Refused(
            f'{label}: tag mutation did not apply cleanly: before=({before_inbox},{before_archived}) '
            f'after=({after_inbox},{after_archived})')
    if restored_archived != 0 or restored_inbox != before_inbox:
        raise common.Refused(
            f'{label}: tag restore did not apply cleanly: before=({before_inbox},{before_archived}) '
            f'restored=({restored_inbox},{restored_archived})')
    return f'inbox {before_inbox}->{after_inbox}->{restored_inbox}'


def _cli_out(argv, env, cwd, timeout=60):
    """Run an untimed verification CLI command and return its stdout."""
    out, _, _ = common.run(argv, env, cwd, timeout, check=True)
    return out


def _notmuch_counts(notmuch, nm_env, work):
    msgs = int(_cli_out([notmuch, 'count', '*'], nm_env, work).strip())
    threads = int(_cli_out([notmuch, 'count', '--output=threads', '*'], nm_env, work).strip())
    return msgs, threads


def _engine_tag_counts(notmuch, romacs_mail, sock, nm_env, rm_env, work):
    nm_inb = int(_cli_out([notmuch, 'count', '--output=threads', 'tag:inbox'], nm_env, work).strip())
    nm_arch = int(_cli_out([notmuch, 'count', '--output=threads', 'tag:archived'], nm_env, work).strip())
    rm_inb = _parse_romacs_count(_cli_out([romacs_mail, 'count', '--socket', str(sock), 'tag:inbox'], rm_env, work))
    rm_arch = _parse_romacs_count(_cli_out([romacs_mail, 'count', '--socket', str(sock), 'tag:archived'], rm_env, work))
    return (nm_inb, nm_arch), (rm_inb, rm_arch)


def _start_daemon(romacs_mail, idx, sock, tmpd, env):
    proc = subprocess.Popen(
        [romacs_mail, 'serve', '--index', str(idx), '--socket', str(sock), '--tmp-dir', str(tmpd)],
        env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    )
    deadline = time.time() + 15
    while time.time() < deadline:
        if sock.exists():
            return proc
        if proc.poll() is not None:
            _, err = proc.communicate(timeout=5)
            raise common.Refused(f'romacs-mail serve exited early: {err[-200:]}')
        time.sleep(0.02)
    proc.terminate()
    proc.wait(timeout=5)
    raise common.Refused('romacs-mail daemon socket did not appear within 15s')


class LoopbackSmtp:
    """Minimal 127.0.0.1 SMTP server with deterministic greeting delay."""

    def __init__(self, delay=SMTP_DELAY_SECONDS):
        self.delay = delay
        self.stop_event = threading.Event()
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.sock.bind(('127.0.0.1', 0))
        self.sock.listen(16)
        self.port = self.sock.getsockname()[1]
        self.thread = threading.Thread(target=self._serve, daemon=True)

    def __enter__(self):
        self.thread.start()
        return self

    def __exit__(self, *_exc):
        self.stop_event.set()
        try:
            self.sock.close()
        except OSError:
            pass
        self.thread.join(timeout=2)

    def _serve(self):
        self.sock.settimeout(0.1)
        while not self.stop_event.is_set():
            try:
                conn, _ = self.sock.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            threading.Thread(target=self._handle, args=(conn,), daemon=True).start()

    def _handle(self, conn):
        with conn:
            conn.settimeout(5)
            time.sleep(self.delay)
            try:
                conn.sendall(b'220 perfbench.local ESMTP\r\n')
                reader = conn.makefile('rwb', buffering=0)
                in_data = False
                while not self.stop_event.is_set():
                    line = reader.readline()
                    if not line:
                        break
                    if in_data:
                        if line in (b'.\r\n', b'.\n'):
                            in_data = False
                            conn.sendall(b'250 OK\r\n')
                        continue
                    cmd = line.decode('ascii', 'replace').strip().upper()
                    if cmd.startswith(('EHLO', 'HELO')):
                        conn.sendall(b'250-perfbench.local\r\n250 SIZE 10485760\r\n')
                    elif cmd == 'DATA':
                        in_data = True
                        conn.sendall(b'354 End data with <CR><LF>.<CR><LF>\r\n')
                    elif cmd == 'QUIT':
                        conn.sendall(b'221 Bye\r\n')
                        break
                    else:
                        conn.sendall(b'250 OK\r\n')
            except OSError:
                pass


def _smtp_send_row(ctx, romacs_mail, work):
    """Compare synchronous GNU smtpmail-send-it vs async Romacs romacs-mail-send-it UI block."""
    gnu_walls, gnu_instrs, rom_walls, rom_instrs = [], [], [], []
    with LoopbackSmtp(SMTP_DELAY_SECONDS) as smtp:
        gnu_env = common.private_env(work, 'mail-smtp-gnu', ctx.engine_env.get('gnu', {}))
        rom_env = common.private_env(work, 'mail-smtp-rom', ctx.engine_env.get('romacs', {}))
        run_dir = ctx.work / 'mr'
        shutil.rmtree(run_dir, ignore_errors=True)
        (run_dir / 'romacs/services').mkdir(parents=True)
        sock = run_dir / 'romacs/services/mail.sock'
        rom_env['XDG_RUNTIME_DIR'] = str(run_dir)
        mail_root = Path(rom_env['HOME']) / 'mail'
        mail_root.mkdir()
        (Path(rom_env['HOME']) / '.netrc').write_text(
            f'machine 127.0.0.1 login bench@example.org port {smtp.port} password dummy\n')
        daemon = _start_daemon(romacs_mail, work / 'smtp.db', sock, work / 'smtp-tmp', rom_env)
        try:
            gnu_form = (
                '(progn (require (quote smtpmail))'
                f' (setq auth-sources nil smtpmail-smtp-server "127.0.0.1" smtpmail-smtp-service {smtp.port}'
                ' smtpmail-stream-type (quote plain) user-mail-address "bench@example.org"'
                ' mail-host-address "example.org")'
                ' (with-temp-buffer'
                ' (insert "From: bench@example.org\\nTo: dest@example.org\\nSubject: Bench\\n\\nHello.\\n")'
                ' (let ((t0 (float-time))) (unless (getenv "PERFBENCH_SKIP") (smtpmail-send-it))'
                ' (princ (format "SMTP_SEC %.6f\\n" (- (float-time) t0))))))'
            )
            rom_form = (
                '(progn (require (quote romacs-mail-send))'
                f' (setq romacs-mail-program {common.parity_live.lisp_string(romacs_mail)}'
                f' romacs-mail-root {common.parity_live.lisp_string(str(mail_root))}'
                f' romacs-mail-accounts (list (list "Bench" :address "bench@example.org" :maildir "Bench"'
                f' :smtp "127.0.0.1:{smtp.port}" :smtp-tls (quote starttls) :smtp-user "bench@example.org"))'
                ' user-mail-address "bench@example.org")'
                ' (romacs-mail-connect)'
                ' (let ((deadline (+ (float-time) 5.0)))'
                ' (while (and (not (romacs-mail-connected-p)) (< (float-time) deadline))'
                ' (accept-process-output nil 0.01)))'
                ' (with-temp-buffer'
                ' (insert "From: bench@example.org\\nTo: dest@example.org\\nSubject: Bench\\n'
                '--text follows this line--\\nHello.\\n")'
                ' (let ((mail-header-separator "--text follows this line--") (t0 (float-time)))'
                ' (unless (getenv "PERFBENCH_SKIP") (romacs-mail-send-it))'
                ' (princ (format "SMTP_SEC %.6f\\n" (- (float-time) t0))))))'
            )

            def sample_one(binary, form, env):
                s_stat, f_stat = ctx.scratch('.stat'), ctx.scratch('.stat')
                try:
                    _, _, setup_i = common.run([binary, '-Q', '--batch', '--eval', form],
                                               {**env, 'PERFBENCH_SKIP': '1'}, work, 60, s_stat, check=True)
                    out, _, full_i = common.run([binary, '-Q', '--batch', '--eval', form],
                                                env, work, 60, f_stat, check=True)
                finally:
                    s_stat.unlink(missing_ok=True)
                    f_stat.unlink(missing_ok=True)
                match = re.search(r'^SMTP_SEC ([0-9.]+)$', out, re.M)
                if not match:
                    raise common.Refused(f'no SMTP_SEC output from {Path(binary).name}')
                net_i = full_i - setup_i if None not in (full_i, setup_i) and full_i > setup_i else None
                return float(match[1]), net_i

            for _ in range(ctx.runs):
                gw, gi = sample_one(ctx.engines['gnu'], gnu_form, gnu_env)
                rw, ri = sample_one(ctx.engines['romacs'], rom_form, rom_env)
                gnu_walls.append(gw)
                gnu_instrs.append(gi)
                rom_walls.append(rw)
                rom_instrs.append(ri)
        finally:
            daemon.terminate()
            try:
                daemon.wait(timeout=5)
            except subprocess.TimeoutExpired:
                daemon.kill()
    note = (f'loopback 127.0.0.1 SMTP ({int(SMTP_DELAY_SECONDS * 1000)} ms server delay): '
            'GNU smtpmail-send-it (blocking) vs Romacs romacs-mail-send-it (async spool RPC)')
    return common.row('mail smtp send UI block', 'mail', 'send',
                      {'instructions': common.median(gnu_instrs), 'wall': common.median(gnu_walls), 'check': None},
                      {'instructions': common.median(rom_instrs), 'wall': common.median(rom_walls), 'check': None},
                      ctx.runs, note)


def _index_cold_and_inc(ctx, notmuch, romacs_mail, work, messages, threads, nm_env, rm_env):
    """Run cold index (with DB size) and incremental +100 index on fresh Maildir."""
    maildir = work / 'maildir'
    write_maildir_batch(maildir, messages, threads)
    cfg = work / 'notmuch-config'
    _write_notmuch_config(cfg, maildir)
    nm_env = {**nm_env, 'NOTMUCH_CONFIG': str(cfg)}
    idx = work / 'romacs-mail.db'

    nm_walls, nm_instrs, rm_walls, rm_instrs = [], [], [], []
    nm_db_bytes = rm_db_bytes = 0
    cold_check = None
    for _ in range(ctx.runs):
        shutil.rmtree(maildir / '.notmuch', ignore_errors=True)
        for p in (idx, Path(f'{idx}-wal'), Path(f'{idx}-shm')):
            p.unlink(missing_ok=True)
        nm_fig, _ = _measure_cli([notmuch, 'new', '--quiet'], nm_env, work, 1, ctx.scratch)
        rm_fig, rm_out = _measure_cli([romacs_mail, 'index', '--root', str(maildir), '--ignore', '.notmuch',
                                       '--index', str(idx)], rm_env, work, 1, ctx.scratch)
        nm_msgs, nm_threads = _notmuch_counts(notmuch, nm_env, work)
        cold_check = verify_index_parity('mail cold index', nm_msgs, nm_threads, rm_out, messages, threads)
        nm_walls.append(nm_fig['wall'])
        nm_instrs.append(nm_fig['instructions'])
        rm_walls.append(rm_fig['wall'])
        rm_instrs.append(rm_fig['instructions'])
        nm_db_bytes = path_bytes(maildir / '.notmuch')
        rm_db_bytes = path_bytes(idx)

    cold_note = (f'{messages} msgs / {threads} threads; '
                 f'DB size notmuch {format_mib(nm_db_bytes)}, romacs-mail {format_mib(rm_db_bytes)}')
    cold = common.row('mail cold index', 'mail', 'run',
                      {'instructions': common.median(nm_instrs), 'wall': common.median(nm_walls),
                       'db_bytes': nm_db_bytes, 'check': cold_check},
                      {'instructions': common.median(rm_instrs), 'wall': common.median(rm_walls),
                       'db_bytes': rm_db_bytes, 'check': cold_check},
                      ctx.runs, cold_note)

    # Incremental +100 messages (+100 single-message threads)
    write_maildir_batch(maildir, INCREMENTAL_MESSAGES, INCREMENTAL_THREADS, start_index=messages)
    nm_inc, _ = _measure_cli([notmuch, 'new', '--quiet'], nm_env, work, 1, ctx.scratch)
    rm_inc, rm_inc_out = _measure_cli([romacs_mail, 'index', '--root', str(maildir), '--ignore', '.notmuch',
                                       '--index', str(idx)], rm_env, work, 1, ctx.scratch)
    inc_msgs, inc_threads = messages + INCREMENTAL_MESSAGES, threads + INCREMENTAL_THREADS
    nm_inc_m, nm_inc_t = _notmuch_counts(notmuch, nm_env, work)
    inc_check = verify_index_parity('mail incremental +100 index', nm_inc_m, nm_inc_t, rm_inc_out, inc_msgs, inc_threads)
    nm_inc['check'] = rm_inc['check'] = inc_check
    inc = common.row('mail incremental +100 index', 'mail', 'run', nm_inc, rm_inc, 1,
                     f'+{INCREMENTAL_MESSAGES} new messages on {messages}-msg corpus')
    return cold, inc, nm_env, idx, inc_threads


def _query_rows(ctx, notmuch, romacs_mail, work, nm_env, rm_env, idx, wanted, expected_threads):
    """Run interactive mail query rows against the indexed corpus with parity checks."""
    sock = ctx.work / 'm.sock'
    sock.unlink(missing_ok=True)
    tmpd = work / 'tmp'
    tmpd.mkdir(exist_ok=True)
    daemon = _start_daemon(romacs_mail, idx, sock, tmpd, rm_env)
    rows = []
    try:
        nm_probe = _cli_out([notmuch, 'search', '--format=json', '--limit=5', RARE_TOKEN], nm_env, work)
        rm_probe = _cli_out([romacs_mail, 'search', '--socket', str(sock), '--limit', '5', RARE_TOKEN], rm_env, work)
        nm_tid = _parse_notmuch_first_thread(nm_probe)
        rm_tid = _parse_romacs_first_thread(rm_probe)

        specs = [
            ('mail search tag:inbox', 'search', 50,
             [notmuch, 'search', '--format=json', '--limit=50', 'tag:inbox'],
             [romacs_mail, 'search', '--socket', str(sock), '--limit', '50', 'tag:inbox'],
             'top 50 inbox threads'),
            ('mail search rare FTS', 'search', 3,
             [notmuch, 'search', '--format=json', '--limit=50', RARE_TOKEN],
             [romacs_mail, 'search', '--socket', str(sock), '--limit', '50', RARE_TOKEN],
             f'rare FTS token ({RARE_TOKEN})'),
            ('mail search common FTS', 'search', 50,
             [notmuch, 'search', '--format=json', '--limit=50', COMMON_TOKEN],
             [romacs_mail, 'search', '--socket', str(sock), '--limit', '50', COMMON_TOKEN],
             f'common FTS token ({COMMON_TOKEN}, ~20% corpus)'),
            ('mail count tag:inbox', 'count', expected_threads,
             [notmuch, 'count', '--output=threads', 'tag:inbox'],
             [romacs_mail, 'count', '--socket', str(sock), 'tag:inbox'],
             'count matching inbox threads'),
            ('mail show thread', 'show', 5,
             [notmuch, 'show', '--format=json', f'thread:{nm_tid}'],
             [romacs_mail, 'show', '--socket', str(sock), rm_tid],
             'full thread render (5 messages)'),
        ]
        for name, kind, expected, nm_cmd, rm_cmd, note in specs:
            if name not in wanted:
                continue
            nm_fig, nm_out = _measure_cli(nm_cmd, nm_env, work, ctx.runs, ctx.scratch)
            rm_fig, rm_out = _measure_cli(rm_cmd, rm_env, work, ctx.runs, ctx.scratch)
            if kind == 'search':
                check = verify_search_parity(name, nm_out, rm_out, expected)
                nm_fig['check'] = rm_fig['check'] = check
            elif kind == 'count':
                nm_c, rm_c = int(nm_out.strip()), _parse_romacs_count(rm_out)
                if nm_c != expected or rm_c != expected:
                    raise common.Refused(f'{name}: count mismatch: expected {expected}, notmuch {nm_c}, romacs-mail {rm_c}')
                nm_fig['check'], rm_fig['check'] = nm_c, rm_c
            elif kind == 'show':
                check = verify_show_parity(nm_out, rm_out, expected_msgs=expected, required_token=RARE_TOKEN)
                nm_fig['check'] = rm_fig['check'] = check
            rows.append(common.row(name, 'mail', 'query', nm_fig, rm_fig, ctx.runs, note))

        if 'mail tag query' in wanted:
            nm_walls, nm_instrs, rm_walls, rm_instrs = [], [], [], []
            tag_check = None
            for _ in range(ctx.runs):
                (nm_inb0, nm_arch0), (rm_inb0, rm_arch0) = _engine_tag_counts(
                    notmuch, romacs_mail, sock, nm_env, rm_env, work)
                f_nm, _ = _measure_cli([notmuch, 'tag', '-inbox', '+archived', '--', f'thread:{nm_tid}'],
                                       nm_env, work, 1, ctx.scratch)
                f_rm, _ = _measure_cli([romacs_mail, 'tag', '--socket', str(sock), '-inbox', '+archived', '--', f'thread:{rm_tid}'],
                                       rm_env, work, 1, ctx.scratch)
                (nm_inb1, nm_arch1), (rm_inb1, rm_arch1) = _engine_tag_counts(
                    notmuch, romacs_mail, sock, nm_env, rm_env, work)
                _cli_out([notmuch, 'tag', '+inbox', '-archived', '--', f'thread:{nm_tid}'], nm_env, work)
                _cli_out([romacs_mail, 'tag', '--socket', str(sock), '+inbox', '-archived', '--', f'thread:{rm_tid}'], rm_env, work)
                (nm_inb2, nm_arch2), (rm_inb2, rm_arch2) = _engine_tag_counts(
                    notmuch, romacs_mail, sock, nm_env, rm_env, work)
                nm_chk = verify_tag_parity('mail tag query (notmuch)', nm_inb0, nm_arch0, nm_inb1, nm_arch1, nm_inb2, nm_arch2)
                rm_chk = verify_tag_parity('mail tag query (romacs-mail)', rm_inb0, rm_arch0, rm_inb1, rm_arch1, rm_inb2, rm_arch2)
                if nm_chk != rm_chk:
                    raise common.Refused(f'mail tag query: transition mismatch: notmuch {nm_chk}, romacs-mail {rm_chk}')
                tag_check = nm_chk
                nm_walls.append(f_nm['wall'])
                nm_instrs.append(f_nm['instructions'])
                rm_walls.append(f_rm['wall'])
                rm_instrs.append(f_rm['instructions'])
            rows.append(common.row('mail tag query', 'mail', 'query',
                                   {'instructions': common.median(nm_instrs), 'wall': common.median(nm_walls), 'check': tag_check},
                                   {'instructions': common.median(rm_instrs), 'wall': common.median(rm_walls), 'check': tag_check},
                                   ctx.runs, '-inbox +archived on target thread (verified & restored)'))
    finally:
        daemon.terminate()
        try:
            daemon.wait(timeout=5)
        except subprocess.TimeoutExpired:
            daemon.kill()
    return rows


def mail_rows(ctx, wanted):
    """Run WANTED mail rows comparing romacs-mail against notmuch + loopback SMTP."""
    selected = [name for name, _ in MAIL_ROWS if name in wanted]
    if not selected:
        return []
    notmuch, romacs_mail = discover_binaries(ctx.engines.get('romacs'), getattr(ctx.args, 'romacs_mail', None))
    reason = missing_reason(notmuch, romacs_mail)
    if reason:
        ctx.skipped.append(reason)
        print(f'  {reason}', flush=True)
        return []

    quick = bool(getattr(ctx.args, 'quick', False))
    messages, threads = (QUICK_MESSAGES, QUICK_THREADS) if quick else (DEFAULT_MESSAGES, DEFAULT_THREADS)
    rows = []
    with tempfile.TemporaryDirectory(prefix='mail-', dir=ctx.work) as directory:
        work = Path(directory)
        nm_env = common.private_env(work, 'nm', {})
        rm_env = common.private_env(work, 'rm', {})
        needs_index = any(n != 'mail smtp send UI block' for n in selected)
        if needs_index:
            cold, inc, nm_cfg_env, idx, total_threads = _index_cold_and_inc(
                ctx, notmuch, romacs_mail, work, messages, threads, nm_env, rm_env)
            if 'mail cold index' in wanted:
                rows.append(cold)
            if 'mail incremental +100 index' in wanted:
                rows.append(inc)
            if any(n not in ('mail cold index', 'mail incremental +100 index', 'mail smtp send UI block')
                   for n in selected):
                rows.extend(_query_rows(ctx, notmuch, romacs_mail, work, nm_cfg_env, rm_env, idx, wanted, total_threads))
        if 'mail smtp send UI block' in wanted:
            rows.append(_smtp_send_row(ctx, romacs_mail, work))
    return rows


__all__ = [
    'COMMON_TOKEN', 'DEFAULT_MESSAGES', 'DEFAULT_THREADS', 'INCREMENTAL_MESSAGES',
    'INCREMENTAL_THREADS', 'LoopbackSmtp', 'MAIL_ROWS', 'QUICK_MESSAGES', 'QUICK_THREADS',
    'RARE_TOKEN', 'SMTP_DELAY_SECONDS', 'discover_binaries', 'format_mib', 'mail_rows',
    'missing_reason', 'path_bytes', 'verify_index_parity', 'verify_search_parity',
    'verify_show_parity', 'verify_tag_parity', 'write_maildir_batch',
]
