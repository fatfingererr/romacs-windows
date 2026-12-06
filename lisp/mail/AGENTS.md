# lisp/mail

Mail UI for the `romacs-mail` daemon (NDJSON, `doc/mail-protocol.org`); thread lists page its read-only SQLite index.

## Boundary

- `lisp/mail/romacs-mail.el`: options, `romacs-mail-account` (pure expansion to
  wire JSON), formatting helpers, the one non-blocking socket, index reads.
- `lisp/mail/romacs-mail-look.el`: `romacs-mail-glyphs`, compact dates, theme-derived
  defface specs (Oklch hues); selected row = `romacs-list-row` + `minibuffer-prompt`
  bar.  An author's face is their address's hash unless `romacs-mail-author-palette`
  (a tree and its pane, or a flat thread) moved them; the tree's formatter
  binds it, since it may run outside the tree's buffer.
- `lisp/mail/romacs-mail-commands.el`: shared commands (tags, `k`, `c` stash, raw,
  pipe, save, `s`, jump, sync), tag-count cache; views set the buffer-local
  `romacs-mail-target-function`.
- `lisp/mail/romacs-mail-home.el`: the `romacs-mail` dashboard (saved searches, async
  `count`, daemon Tags, `romacs-working` per account); a saved search's `:key`
  works under `j` (a popup of the searches), never as a top-level key.
- `lisp/mail/romacs-mail-search.el`: the `romacs-list-rows-mode` thread list; `s`
  previews as typed, with `romacs-mail-find.el`'s reader (people from `addresses`,
  `tag:`, `date:`; hit lines; `romacs-mail-find-capable-p` gates new requests).
- `lisp/mail/romacs-mail-show.el`: viewer (flat, or a tree's pane), quote folding,
  `part` fetching, `mm-decode`/EPG crypto; `romacs-mail-thread-view` picks.
- `lisp/mail/romacs-mail-tree.el`: `tree` rows in a `romacs-rows-sequence` list, reply
  graph drawn from row depths; a filter (the daemon's `filter`, or a search's
  `matches`) dims the rest; the pane follows point after an idle delay, marks read.
- `lisp/mail/romacs-mail-send.el`: `romacs-mail-user-agent`, compose, reply/forward
  account matching, non-blocking outbox spool sending.

## Contracts

- Never block on the daemon: async RPCs; startup is detached `make-process` + retry.
- Pass `search`'s `from`, `where`, `args` unchanged to `romacs-rows-sql`: no SQL in Lisp.
- `lisp/session/romacs-defaults.el`: `C-x m` and `read-mail-command` run `romacs-mail`,
  `mail-user-agent` is `romacs-mail-user-agent`; accounts are `romacs-mail-account`
  forms in user init.
- Keys follow notmuch 0.40's maps and meanings; extras sit on keys notmuch
  leaves free; the keymaps are the reference.  Deviations: show's `TAB` is
  next button and `RET` folds; tree fold `H`, only-author `O`; flat/tree `T`;
  flag/spam under `k`; unread jumps `}` `{`.  Not done: `e`, `B` `F` `b`, `Z` `U`.

## Tests

`tools/test-ert` on `test/romacs/lisp/mail/romacs-mail-tests.el` (fake daemon:
bind `romacs-mail-tests--capabilities` for new requests) and `...-e2e-tests.el`
(`ROMACS_MAIL_PROGRAM`); lint: `tools/romacs-lint`.

## Traps

- `h` is `keymap-popup`'s menu key (`?` too) in every map: binding it breaks `?`.
- `message-send-mail-function` gets `mail-header-separator` still in: call
  `mail-sendmail-undelimit-header`, strip `Fcc`; the daemon owns sent copies.
- Tree: a row shows read when its pane sends the `unread` removal
  (`romacs-mail-tree-message-read`), skipping that `changed` (`romacs-mail-tree--own-changes`);
  others refetch `tree`, redrawn in place; the pane keeps point and window start.
  `s` reads, and `j`'s popup picks, before the pane closes, so `C-g` leaves both.
- A `tree` reply reads the index only; `snippets` events fill rows later and
  survive refetches: a cold disk never delays rows.  Never hard-code face
  colours or use the theme's dim/comment shade.
