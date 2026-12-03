# crates/romacs-store

The buffer store: versioned text, markers, properties, overlays, locals and
undo as Rust data, edited by serializable ops and transactions.

## Boundary

- No dependency on the VM. A Lisp value is the generic `V: Value`; the VM
  supplies it and owns rooting. The store never reads a `V` beyond `is_nil`.
- A Lisp marker or overlay is a handle to an `AnchorId`. The VM keeps the
  handle; the position lives here.
- Readers (snapshots, `LineView`) never mutate a tree node: a snapshot is a
  clone, and a write copies the path it touches.

## Contracts

- Positions are byte offsets into GNU's internal form; `Text` converts to
  characters and lines in O(log n). Undo entries count characters from 0.
- `Buffer::apply` takes one `Op`, bumps the version and logs it; `since(V)`
  gives the ops after version V while the log holds them (`LOG_KEEP`).
- A `Txn` edits a clone of the head. `Store::commit` replaces the head when
  nothing landed since its base, else rebases: the transaction stays as
  written and the concurrent ops are transformed over it (`ops::transform`).
  A deletion covers only text that existed at its version; inserts at one
  position are ordered by `Rank`, lower first. A commit is one undo group.
- Undo is one history in the store; `buffer-undo-list` is a view of it.
  Lisp's writes map to `UndoEdit`: `t` is `Set(None)`, a pushed nil is
  `Boundary`, a popped head is `Pop`, a new list is `Set`. An entry with no
  store form is `Entry::Lisp`, kept and handed back, never read.
- Buffer-locals live in `Locals`, transactional like the text; the core's
  variables carry a `TypedLocal` read in O(1).

## Tests

- `cargo test --offline -p romacs-store`: unit tests per module, GNU
  semantics in `crates/romacs-store/tests/gnu_semantics.rs`, rebase
  properties in `crates/romacs-store/tests/rebase.rs`.

## Traps

- Overlay queries scan every overlay (O(o)); an interval index is owed
  before a buffer holds thousands.
- Marker and overlay tables are copied whole on the first write after a
  snapshot (O(m) per generation).
- Undo writes made inside a transaction are not rebased at commit.

## Decisions

- One sequencer per buffer and a rope with transformed ops, not a CRDT:
  Zed's model cost 16x an insert. No replicas, ever.
- Category properties are not consulted for stickiness.
