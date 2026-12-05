# lisp/mail

Built-in mail UI (`lisp/mail/romacs-mail.el` and siblings) talking to the
`romacs-mail` daemon over NDJSON (`doc/mail-protocol.org`) and paging thread
lists directly from its read-only SQLite index.

## Boundary

- `lisp/mail/romacs-mail.el` owns options, `romacs-mail-account`, pure account
  expansion to wire JSON, theme-derived faces, formatting helpers, the single
  non-blocking socket connection, and read-only SQLite index access.
- `lisp/mail/romacs-mail-home.el` owns the `romacs-mail` dashboard (saved
  searches with async `count`, per-account `romacs-working` indicators).
- `lisp/mail/romacs-mail-search.el` owns the `romacs-list-rows-mode` thread
  list (`romacs-rows-sql`) and notmuch-style tag/action bindings.
- `lisp/mail/romacs-mail-show.el` owns the thread viewer (flat, or one message
  as a tree's pane), quote folding, attachment `part` fetching, and GNU
  `mm-decode` / EPG crypto decoding for signed/encrypted mail.
  `romacs-mail-show` opens a thread as `romacs-mail-thread-view` says.
- `lisp/mail/romacs-mail-tree.el` owns the thread tree (`tree` rows in a
  `romacs-rows-sequence` list) and its message pane, which follows point
  after an idle delay and marks the shown message read.
- `lisp/mail/romacs-mail-send.el` owns `romacs-mail-user-agent`, compose,
  reply/forward account matching, and non-blocking outbox spool sending.

## Contracts

- Never block the main loop waiting on the daemon; every RPC is async with a
  callback, and daemon startup uses detached `make-process` + async retry.
- Pass `from`, `where`, and `args` from `search` unchanged to `romacs-rows-sql`;
  never construct SQL in Lisp.
- `lisp/session/romacs-defaults.el` binds `C-x m` to `romacs-mail`, sets
  `read-mail-command` to `romacs-mail`, and sets `mail-user-agent` to
  `romacs-mail-user-agent`.
- Account configuration in user init uses `romacs-mail-account`:

```elisp
(romacs-mail-account "Work"
  :address "me@example.org" :name "Me"
  :imap "imap.example.org" :smtp "smtp.example.org:587"
  :maildir "~/Mail/Work" :sync 'two-way)

(romacs-mail-account "Personal"
  :address "me@example.com" :name "Me"
  :provider 'gmail :pass "mail/personal")

(romacs-mail-account "Domain"
  :address "user@example.org" :name "User"
  :imap "imap.example.org:993" :smtp "smtp.example.org:587"
  :sync 'pull :folders '("INBOX" ("Sent" . pull-push)))
```

## Tests

- Unit/fake-daemon ERT: `test/romacs/lisp/mail/romacs-mail-tests.el` via `tools/test-ert`.
- Daemon e2e ERT: `test/romacs/lisp/mail/romacs-mail-e2e-tests.el` via `tools/test-ert`.
- Lint: `tools/romacs-lint` on `lisp/mail/romacs-mail*.el`.

## Traps

- `message-send-mail-function` receives a buffer still containing
  `mail-header-separator`; call `mail-sendmail-undelimit-header` and strip
  `Fcc` before writing the spool file so the daemon owns sent copies.
- The tree applies a mark-read to its row at once and skips the `changed`
  that tag causes (`romacs-mail-tree--own-changes`); any other `changed`
  refetches `tree`, redrawn in place when the rows are the same.
- Never hard-code colours in faces; derive all tag and avatar chips from theme
  and standard faces.
