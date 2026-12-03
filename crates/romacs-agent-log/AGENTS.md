# crates/romacs-agent-log

Agent harnesses' own logs read as a chat's transcript, a page at a time:
the end first, the rest as the chat asks. Pure Rust, no evaluator; it only
reads files. Claude Code's project transcript is the one harness so far.

## Boundary

- It selects which lines a page shows, in the file's order, and the seams
  between them. What a line says stays the harness's Lisp adapter's to
  read (`lisp/agents/romacs-agent-claude-history.el`).
- It never writes, and never reads a whole log at once: every read is
  counted where it happens (`lines.rs`) and held to the fill's cap.

## Contracts

- `Transcript::open` reads one byte of each log, the one before its end
  (given, or its file's), and gives one hole over them all.
- The hole's token is the caller's, given to `open`, and stays: `fill`
  returns the page's items in the file's order, and what is left of the
  hole under that token, before them reading up, after them reading down.
  Every fill takes a line or frames one further, so it makes headway,
  though a page may show nothing.
- A page shows user and assistant lines, not meta or sidechain. It ends
  at a turn's start once it shows `Budget::lines`, else past twice as
  many, `Budget::bytes` shown or `Budget::scan` read, never between a call
  and its result in one turn. No fill reads past `Budget::cap`, prefetch
  included, with no exception; `Page::unpaired` counts the pairs it cut.
- A record longer than the cap is never read whole: framing it resumes
  across fills, then a 4 KiB head tells its kind. A hidden kind is
  dropped; the rest are one `Item::Large` row each.
- `SeamKind::Earlier` comes before a conversation line, no tool's result,
  whose `parentUuid` is none of the last non-result link and the results
  and progress lines since; it claims nothing of what the user did. A
  compaction's boundary is a `SeamKind::Summarized` row. A seam sits at
  its line's offset; none is told across logs or past an unread record.
- A log's last line with no newline is passed over: `Page::writing` for the
  session's last log, `Page::torn` for an earlier one.

## Tests

- `cargo test -p romacs-agent-log` covers lines, records and pages, the
  read bounds by the thread's `rchar`, every cut and random orders of
  fills against rows said by hand; every log in it is made by the test.
- `crates/romacs-agent-log/examples/first_page.rs` times a log's first page.

## Traps

- Results name their call's line, in any order; old logs name `progress`.
- Reading up cannot see the line above a page's top: the hole keeps its
  check, and an Up page never ends with one held below a row (the cap
  drops it then, never moves it).

## Decisions

- File order, not Claude Code's resume walk: the chat shows what the user
  saw stream, an abandoned turn stays above a seam, and one paging model
  fits every harness whose log is in its own order.
- Pages carry raw JSON lines, not chat events: the Lisp renderer draws
  each line on its own, so a message's blocks may fall on two pages.
