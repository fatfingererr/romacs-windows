# crates/romacs-agent-log

Agent harnesses' own logs read as a chat's transcript, a page at a time:
the end first, the rest as the chat asks. Pure Rust, no evaluator; it only
reads files. Claude Code's project transcript is the one harness so far.

## Boundary

- It selects which lines a page shows, in the file's order, and marks
  rewinds. What a line says stays the harness's Lisp adapter's to read
  (`lisp/agents/romacs-agent-claude-history.el`).
- It never writes, and never reads a whole log at once: every read is
  counted where it happens (`lines.rs`) and bounded by the page's budget.

## Contracts

- `Transcript::open` reads one byte of each log, the one before its end
  (given, or its file's), and gives one hole over them all.
- The hole's token is the caller's, given to `open`, and stays: `fill`
  returns the page's items in the file's order, and what is left of the
  hole under that token, before them reading up, after them reading down.
  Every fill takes a line or passes over part of one being written, so the
  hole always shrinks, though a page may show nothing.
- A page shows the lines the chat draws: user and assistant lines, not
  meta, not sidechain. It ends at a turn's start once it shows
  `Budget::lines`, else past twice as many, `Budget::bytes` shown or
  `Budget::scan` read, never between a call and its result in one turn.
  No page reads past `scan` and four times `bytes`, but for its first line;
  `Page::unpaired` counts the pairs that cut.
- `Item::Rewound` comes before a turn's start whose `parentUuid` is not the
  uuid of the conversation line before it. A hole keeps one uuid for each
  edge, so both directions mark the same places. No rewind is told across
  logs.
- A log's last line with no newline is passed over: `Page::writing` for the
  session's last log, `Page::torn` for an earlier one.

## Tests

- `cargo test -p romacs-agent-log` covers lines, records and pages, the
  read bounds by the thread's `rchar`, and 200 random orders of fills
  against one pass down; every log in it is made by the test.
- `crates/romacs-agent-log/examples/first_page.rs` times a log's first
  page and says what it read.

## Traps

- A parallel call's result names the line that made its call, not the
  line before it, and `progress` lines are never links (the installed
  CLI's `isChainParticipant`): only a turn's start is checked for a
  rewind, against the last linked line before it.
- Reading up cannot see the line before the page's first turn: the hole
  keeps that turn's parent, and the fill that reaches it marks it.

## Decisions

- File order, not Claude Code's resume walk: the chat shows what the user
  saw stream, an abandoned turn stays with a mark, and one paging model
  fits every harness whose log is in its own order.
- Pages carry raw JSON lines, not chat events: the Lisp renderer draws
  each line on its own, so a message's blocks may fall on two pages.
