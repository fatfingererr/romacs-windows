# lisp/mail

Built-in mail UI (`lisp/mail/romacs-mail.el` and siblings) talking to the
`romacs-mail` daemon over NDJSON (`doc/mail-protocol.org`) and paging thread
lists directly from its read-only SQLite index.

## Boundary

- `lisp/mail/romacs-mail.el` owns options, `romacs-mail-account`, pure account
  expansion to wire JSON, theme-derived faces, formatting helpers, the single
  non-blocking socket connection, and read-only SQLite index access.
- `lisp/mail/romacs-mail-look.el` owns what views draw with: the
  `romacs-mail-glyphs` defcustom, compact dates, and faces derived from the
  theme (author, chip and flag hues in Oklch, snippet, rail, context,
  muted) as defface specs, legible on the default and the selected-row
  background.  The selected row is the list's `romacs-list-row` with the
  accent (`minibuffer-prompt`) bar, as in the search list.  An author's face is the one their address
  hashes to, unless the view's `romacs-mail-author-palette` (set by a tree
  and its pane, or a flat thread) moved them to a free one; the tree's
  formatter binds it, since it may run outside the tree's buffer.
- `lisp/mail/romacs-mail-commands.el` owns the commands every view shares
  (tagging, the `k` tag menu, `c` stash, raw/pipe/save, `s` query
  completion, jump, sync) and the tag-count cache.  A view says what they
  act on through the buffer-local `romacs-mail-target-function`.
- `lisp/mail/romacs-mail-home.el` owns the `romacs-mail` dashboard (saved
  searches with async `count`, a Tags section from the daemon's `tags`,
  per-account `romacs-working` indicators).
- `lisp/mail/romacs-mail-search.el` owns the `romacs-list-rows-mode` thread
  list (`romacs-rows-sql`).
- `lisp/mail/romacs-mail-show.el` owns the thread viewer (flat, or one message
  as a tree's pane), quote folding, attachment `part` fetching, and GNU
  `mm-decode` / EPG crypto decoding for signed/encrypted mail.
  `romacs-mail-show` opens a thread as `romacs-mail-thread-view` says.
- `lisp/mail/romacs-mail-tree.el` owns the thread tree (`tree` rows in a
  `romacs-rows-sequence` list), its reply graph (drawn in Lisp from row
  depths), its filter (matches plus dim ancestor context rows) and its
  message pane, which follows point after an idle delay and marks the shown
  message read.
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

## Keys

Keys follow notmuch 0.40's own maps (`notmuch-common-keymap`, search, show,
tree, hello) with notmuch's meanings; Romacs extras sit on keys notmuch
leaves free.  `h` is reserved: it opens every `keymap-popup` map's menu.
`?` shows the same menu.

| Key           | Home              | Search             | Show / pane         | Tree                 |
|---------------|-------------------|--------------------|---------------------|----------------------|
| `RET`         | open search/tag   | open thread        | fold/open at point  | read in pane         |
| `TAB` `S-TAB` | next/prev item    |                    | next button         | next button in pane  |
| `n` `p`       | next/prev line    | (line motion)      | next/prev message   | next/prev matching   |
| `N` `P`       |                   |                    | next/prev message   | next/prev message    |
| `}` `{`       |                   |                    |                     | next/prev unread     |
| `]` `[` `^`   |                   |                    |                     | sibling, parent      |
| `SPC` `DEL`   |                   | scroll             |                     | scroll pane          |
| `b` `<` `>`   |                   | scroll, first/last |                     |                      |
| `s`           | search            | search             | search              | search               |
| `j`           | saved search      | saved search       | saved search        | saved search         |
| `t`           | search by tag     | filter by tag      | search by tag       | filter by tag        |
| `l` `/`       |                   | limit query, rows  |                     | filter               |
| `E` `S`       |                   | edit, save search  |                     |                      |
| `z`           |                   | open as tree       |                     |                      |
| `T`           |                   |                    | tree/flat view      | flat view            |
| `H` `O`       |                   |                    |                     | fold replies, author |
| `a` `x`       |                   | archive (`x` quit) | archive, next (/quit) | same               |
| `A` `X`       |                   |                    | archive thread (/quit) | same            |
| `+` `-` `*`   |                   | tag, untag, all    | tag, untag, thread  | tag, untag, thread   |
| `k`           |                   | tag menu           | tag menu            | tag menu             |
| `d`           |                   | delete             | delete              | delete               |
| `c`           |                   | copy menu          | copy menu           | copy menu            |
| `V` `w` `\|`  |                   |                    | raw, save, pipe     | raw, save, pipe      |
| `$`           |                   |                    | signature           |                      |
| `r` `R` `f`   |                   | reply, all, fwd    | reply, all, fwd     | reply, all, fwd      |
| `m`           | compose           | compose            | compose             | compose              |
| `=` `g`       | refresh           | refresh (`u` too)  | refresh             | refresh              |
| `G`           | sync (`U` too)    | sync               | sync                | sync                 |
| `q`           | quit              | quit (`x` too)     | quit                | quit                 |

`k` (notmuch-tagging-keys): `a` archive, `u` unread, `f` flag, `s` spam,
`S` not spam, `d` delete.  `c` (stash): `i` id, `f` from, `t` to, `s`
subject, `F` file, `T` tags, `q` query.  `s` completes `tag:`, `folder:`
and saved search names; `+`/`-` complete over the index's tags.  On home,
saved searches with their own `:key` shadow these.  In the tree, `s` and
`j` read first and close the pane only then: `C-g` leaves both as they were.

Deviations from notmuch: `TAB` in show moves to the next button and `RET`
folds (notmuch: `RET` opens a part); the tree's fold is `H` and only-author
is `O` (notmuch-tree's `o` is sort order, not done); the flat/tree toggle is
`T` (`v` is notmuch-tree's view-mime); flag and spam live under `k`; unread
jumps are `}`/`{`.  Not done: `e` resume, `B`/`F`/`b` browse and flatten,
`Z`/`U` unthreaded.

## Tests

- Unit/fake-daemon ERT: `test/romacs/lisp/mail/romacs-mail-tests.el` via `tools/test-ert`.
- Daemon e2e ERT: `test/romacs/lisp/mail/romacs-mail-e2e-tests.el` via `tools/test-ert`.
- Lint: `tools/romacs-lint` on `lisp/mail/romacs-mail*.el`.

## Traps

- `message-send-mail-function` receives a buffer still containing
  `mail-header-separator`; call `mail-sendmail-undelimit-header` and strip
  `Fcc` before writing the spool file so the daemon owns sent copies.
- The tree shows a row read when its pane sends the `unread` tag removal
  (`romacs-mail-tree-message-read`), not before, and skips the `changed`
  that tag causes (`romacs-mail-tree--own-changes`); any other `changed`
  refetches `tree`, redrawn in place when the rows are the same.  The pane
  keeps point and window start when the same message renders again.
- A `tree` reply reads the index only.  The daemon then reads the message
  files on another thread and sends that client a `snippets` event
  (`{thread, snippets: {id: text}}`); the tree fills them into its rows in
  place and keeps them across refetches, so a cold disk never delays the
  rows.
- Never hard-code colours in faces; derive all tag and author colours from
  the theme (`romacs-mail-look.el`), never its dim/comment shade.
- `h` is `keymap-popup`'s menu key in every map: binding it breaks `?`.
