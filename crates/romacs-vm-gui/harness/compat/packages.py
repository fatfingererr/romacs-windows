"""The package journeys (ROOT-REDESIGN-METHOD A1): one or more per package with a UI.

Each `prepare' makes its package's fixtures in the session's private HOME
(journeys.py describes the fields).  Nothing reads a user's mail, chats,
agent sessions or databases: the mail is notmuch_fixture.py's synthetic
store, the repository and the gnosis database are made here, the agents run
the stand-in harnesses, and the chat is offline.
"""
import os
from pathlib import Path
import subprocess
import sys

HARNESS = Path(__file__).resolve().parent.parent
FIXED_TIME = 1767225600  # 2026-01-01T00:00:00Z


def j(name, steps, package, visit=None, **extra):
    return dict(name=name, steps=steps, package=package, visit=visit, setup=extra.pop('setup', None), **extra)


def mail(home):
    """A synthetic notmuch store (notmuch_fixture.py) at a fixed anchor."""
    sys.path.insert(0, str(HARNESS))
    import notmuch_fixture
    env = notmuch_fixture.build(home / 'mailroot', FIXED_TIME)
    return env, ("(require 'notmuch)\n"
                 '(setq compat-capture-volatile (list "[0-9]\\\\{8\\\\}-[0-9]\\\\{6\\\\}"))\n'
                 '(setq user-full-name "Owner Example" user-mail-address "owner@example.org")\n')


def repo(home):
    """A three-commit git repository at ~/repo, its authors and dates fixed."""
    work = home / 'repo'
    work.mkdir()
    env = dict(os.environ, HOME=str(home), GIT_CONFIG_NOSYSTEM='1', GIT_AUTHOR_NAME='Compat',
               GIT_AUTHOR_EMAIL='compat@example.org', GIT_COMMITTER_NAME='Compat',
               GIT_COMMITTER_EMAIL='compat@example.org')
    for key in ('GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE'):
        env.pop(key, None)

    def git(*args, extra=None):
        subprocess.run(['git', '-C', str(work), *args], env=dict(env, **(extra or {})), check=True,
                       capture_output=True)
    git('init', '-q', '-b', 'main')
    for n, text in enumerate(['first\n', 'first\nsecond\n', 'first\nsecond\nthird\n']):
        (work / 'a.txt').write_text(text)
        stamp = f'{FIXED_TIME + n * 3600} +0000'
        git('add', 'a.txt')
        git('-c', 'commit.gpgsign=false', 'commit', '-q', '-m', f'Commit {n + 1}',
            extra={'GIT_AUTHOR_DATE': stamp, 'GIT_COMMITTER_DATE': stamp})
    return {}, "(require 'vc-plus)\n(vc-plus-mode 1)\n"


def shell(home):
    """romacs-term over a plain sh with a fixed prompt."""
    return {'SHELL': '/bin/sh', 'PS1': '$ ', 'ENV': ''}, "(require 'romacs-term)\n"


GNOSIS = """(require 'gnosis)
(setq gnosis-dir (expand-file-name "~/gnosis/") gnosis-vc-auto-push nil)
(setq compat-capture-volatile (list "[0-9]\\\\{4\\\\}-[0-9]\\\\{2\\\\}-[0-9]\\\\{2\\\\}"))
(make-directory gnosis-dir t)
(gnosis-db-init)
(gnosis-add-thema-fields "basic" "Two plus two?" nil (list "four") "" (list "compat") 0 nil nil 101)
(gnosis-add-thema-fields "basic" "Capital of Greece?" nil (list "athens") "" (list "compat") 0 nil nil 102)
"""


def gnosis(home):
    """A fresh gnosis database at ~/gnosis with two basic themata."""
    return {}, GNOSIS


def agents(home):
    """romacs-agent on the stand-in harnesses (fake_harness.py, fake_codex.py)."""
    (home / '.claude').mkdir()
    (home / 'codex').mkdir()
    return ({'FAKE_HARNESS_LOG': str(home / '.cache/harness-calls.jsonl')},
            "(require 'romacs-agent)\n"
            '(setq compat-capture-volatile (list "[0-9]+:[0-9][0-9]\\\\(?::[0-9][0-9]\\\\)?"))\n'
            f'(setq romacs-agent-claude-program "{HARNESS / "fake_harness.py"}"\n'
            '      romacs-agent-providers (list (cons "claude" "~/.claude")\n'
            f'        (list "codex" :config-dir "{home / "codex"}" :program "{HARNESS / "fake_codex.py"}"'
            ' :arguments nil)))\n')


JABBER = """(progn
  (require 'jabber)
  (advice-add 'jabber-connection-bare-jid :override (lambda (_jc) "me@example.com"))
  (advice-add 'jabber-db-get-chat-encryption :override (lambda (&rest _) nil))
  (switch-to-buffer (jabber-chat-create-buffer 'compat-offline "friend@example.com"))
  t)"""

# notmuch-hello's shape (crates/romacs-vm/tests/parked_turns.rs): a command
# erases a buffer and redraws it around a process wait, and the next key
# redraws the same buffer during that wait.
HELLO_REFRESH = """(progn
  (global-set-key [f8] (lambda () (interactive)
    (with-current-buffer (get-buffer-create "s1-hello")
      (erase-buffer)
      (insert "Welcome. You have ")
      (insert (progn (call-process "sleep" nil nil nil "0.2") "7 messages.\\n"))
      (insert "searches\\n"))))
  (global-set-key [f10] (lambda () (interactive)
    (with-current-buffer (get-buffer-create "s1-hello")
      (erase-buffer)
      (insert "Welcome. You have 7 messages.\\nsearches\\n"))))
  t)"""

SEARCH_DONE = '(and (derived-mode-p (quote notmuch-search-mode)) (not (get-buffer-process (current-buffer))))'
AGENT_START = '(progn (romacs-agent-show (romacs-agent-start "~/j/" "say hello from the fake harness")) t)'
AGENT_IDLE = ('(and (romacs-agent-sessions) (seq-every-p (lambda (s) (eq (romacs-agent-state s) (quote idle)))'
              ' (romacs-agent-sessions)))')
SEND = '(progn (romacs-agent-send (car (romacs-agent-sessions)) "say streamed reply") t)'
TERM_DONE = '(save-excursion (goto-char (point-min)) (search-forward "compat-42\\n" nil t))'
LOG_DONE = '(let ((b (get-buffer "*vc-change-log*"))) (and b (not (get-buffer-process b))))'

JOURNEYS = [
    j('dired', ['C-x d', 'C-a C-k', '"~/j/tree/"', 'RET', 'n', 'n', 'm', 'n', 'm', 'g', 'u', 'C-n', 'RET'],
      'dired', visit='text.txt'),
    j('notmuch-hello', ['M-x', '"notmuch"', 'RET'], 'notmuch', prepare=mail),
    j('notmuch-search', ['M-x', '"notmuch-search"', 'RET', '"tag:unread"', 'RET', {'until': SEARCH_DONE}, 'n', 'n'],
      'notmuch', prepare=mail),
    j('notmuch-show', ['M-x', '"notmuch-search"', 'RET', '"tag:unread"', 'RET', {'until': SEARCH_DONE},
                       'M-<', 'RET', {'until': '(derived-mode-p (quote notmuch-show-mode))'}, 'n', 'n'],
      'notmuch', prepare=mail),
    # Reply from the thread just shown: the key after RET must run once
    # notmuch-show has finished (and marked the message read, renaming its
    # file), as in GNU.  A build that reads the next key during show's
    # process wait replies to a half-built buffer or a renamed file.
    j('notmuch-show-reply', ['M-x', '"notmuch-search"', 'RET', '"tag:unread"', 'RET', {'until': SEARCH_DONE},
                             'M-<', 'RET', {'until': '(derived-mode-p (quote notmuch-show-mode))'}, 'r',
                             {'until': '(derived-mode-p (quote message-mode))'}], 'notmuch', prepare=mail),
    j('notmuch-reply', ['M-x', '"notmuch-search"', 'RET', '"tag:unread"', 'RET', {'until': SEARCH_DONE},
                        'M-<', 'n', 'r', {'until': '(derived-mode-p (quote message-mode))'}], 'notmuch', prepare=mail),
    j('notmuch-hello-refresh', [{'raw': '<f8> <f10>'}, {'sleep': 1}], 'notmuch', setup=HELLO_REFRESH),
    j('jabber-chat', ['"hello there"', 'C-a', 'M-f', 'C-e', 'M-<', 'M->'], 'jabber', setup=JABBER),
    j('gnosis-review', ['M-x', '"gnosis-review"', 'RET', {'raw': 'd'}, {'sleep': 1}, '"four"', 'RET', {'sleep': 1},
                        'n', {'sleep': 1}, '"athens"', 'RET', {'sleep': 1}], 'gnosis', prepare=gnosis),
    j('agent-composer', [{'until': AGENT_IDLE}, '"say typed in the composer"', 'DEL DEL', 'C-a', 'C-e'],
      'romacs-agent', prepare=agents, setup=AGENT_START),
    j('agent-streaming', [{'until': AGENT_IDLE}, {'eval': SEND}, {'sleep': 1}, {'until': AGENT_IDLE}],
      'romacs-agent', prepare=agents, setup=AGENT_START),
    j('agent-board', [{'until': AGENT_IDLE}, 'M-x', '"romacs-agent-board"', 'RET'], 'romacs-agent',
      prepare=agents, setup=AGENT_START),
    # The terminal's keys go to its program, not through the command loop:
    # they are sent, then the output is waited for.
    j('romacs-term-shell', ['M-x', '"romacs-term"', 'RET', {'sleep': 1}, {'send': '"echo compat-$((6*7))"'},
                            {'send': 'RET'}, {'until': TERM_DONE}], 'romacs-term', prepare=shell),
    j('vc-plus-log', ['C-x v l', {'until': LOG_DONE}, 'n'], 'vc-plus', visit='../repo/a.txt', prepare=repo),
]
