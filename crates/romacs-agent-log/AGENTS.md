# crates/romacs-agent-log

Agent harnesses' own logs read as a chat's transcript, a page at a time:
the end first, the rest as the chat asks. Pure Rust, no evaluator; it only
reads files. Claude Code's project transcript is the one harness so far.

## Boundary

- It selects which lines a page shows and in what order. What a line says
  stays the harness's Lisp adapter's to read
  (`lisp/agents/romacs-agent-claude-history.el`).
- It never writes, and never reads a whole log at once: a page reads about
  its byte budget, from a hole's end or its start.

## Contracts

- `Transcript::open` gives one hole over all of a session's logs, each read
  to its end given or its file's, a line still being written left out.
- `fill` spends its token and returns the page's lines, in the transcript's
  order, with at most one new hole: before them reading up, after them
  reading down. Every fill reads a line, so a hole always shrinks, but a
  page may show none (a long abandoned branch).
- A page ends only before a line: never between a call and its result,
  never between two lines of one message. It ends at a turn's start once it
  shows `Budget::lines`, else at twice as many, or past `Budget::bytes`
  shown (the chat's main-thread draw) or `Budget::scan` read (off main).
  Four times `bytes` past a limit it ends anyway, and `Page::unpaired`
  counts the pairs it cut.
- Reading up shows the conversation: the walk back through every line with
  a uuid (`parentUuid`, a compaction's `logicalParentUuid`), shown or not.
  Reading down shows the file's order and sets `Page::forked` at a rewind.

## Tests

- `cargo test -p romacs-agent-log` covers lines, records, the walk and
  pages; every log in it is made by the test.
- `crates/romacs-agent-log/examples/first_page.rs` times a log's first
  page and says what it read.

## Traps

- A parallel call's result names the line that made its call, not the line
  before it (the installed CLI's own writer), so it is off the walk. Claude
  Code's resume puts such lines back by message and call id
  (`tengu_chain_parallel_tr_recovered`); `chain.rs` does the same, and a
  page keeps a result with its call so the claim lands in order, unless
  the hard limit cut them (`Page::unpaired`).
- A line naming itself as its parent ends the walk there, and the walk goes
  on from the nearest line before it; Claude Code falls back by time.
- A uuid the walk wants that no line has is only known at the first log's
  start: everything passed over until then is not shown, and the page says
  `lost`. Claude Code instead takes the nearest line by time.

## Decisions

- Pages carry raw JSON lines, not chat events: today's Lisp renderer reads
  them, and one mapper per harness is enough until a Rust renderer needs
  typed rows.
- A hole's token names an entry in the transcript's table: its byte range
  across logs and the walk's state, which a bare offset cannot carry.
