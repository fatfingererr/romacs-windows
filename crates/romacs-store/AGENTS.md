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
- Undo: the crate's history (`Undo`, `undo_entry`) predates the ruling that
  step 1 has none; `buffer-undo-list` stays a Lisp list and the module goes.
  What stays is the op log, each op named by its version, for step 2's view.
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
- Step 2's `buffer-undo-list` view keeps `eq`: one cons per op, made the
  first time Lisp reads it and kept by op id, so a second read returns the
  same cells. A `setcar` or `setcdr` on a view cell is found by a header bit
  the view sets on its own cells (the collector's DIRTY bits are cleared by a
  collection): the write barrier queues the cell, and the view maps the
  queued writes back onto the log at commit.
