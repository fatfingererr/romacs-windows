# crates/romacs-store

The buffer store: versioned text, markers, properties and overlays as Rust
data, edited by serializable ops and transactions.

## Boundary

- No dependency on the VM. A Lisp value is the generic `V: Value`; the VM
  supplies it and owns rooting. The store never reads a `V` beyond `is_nil`.
- A Lisp marker or overlay is a handle to an `AnchorId`. The VM keeps the
  handle; the position lives here.
- Readers (snapshots, `LineView`) never mutate a tree node: a snapshot is a
  clone, and a write copies the path it touches.

## Contracts

- Positions are byte offsets into GNU's internal form; `Text` converts to
  characters and lines in O(log n).
- `Buffer::apply` takes one `Op`, bumps the version, logs it and returns a
  `Delta` (old range, new length, removed text with its runs, changed
  property segments) for the VM's undo records and indexes; `since(V)`
  gives the ops after version V while the log holds them (`LOG_KEEP`).
- `modiff`/`chars_modiff` are GNU's ticks, not versions.
- A `Txn` edits a clone of the head and commits only when nothing landed
  since its base; otherwise `CommitError::Conflict`, and the caller
  serializes by the buffer's lock. Merging concurrent edits is parked.
- A `TextId` names a text, which indirect buffers share. Each buffer's
  point and narrowing are a plain `Place` the VM keeps; `apply` shifts the
  one it is given, and other buffers' places are parked as anchors.
- Edits and property changes stay inside the place's narrowing (GNU
  signals `args-out-of-range`); markers and overlays may lie outside it.
- Overlays are geometry plus typed fields (`evaporate`, `invisible`) the VM
  lowers from its plists; an empty evaporating overlay goes at once.
- Undo and locals stay in the VM; step 2's undo view reads the op log.

## Tests

- `cargo test --offline -p romacs-store`: unit tests per module, and GNU
  semantics in `crates/romacs-store/tests/gnu_semantics.rs`.

## Traps

- Overlay queries scan every overlay (O(o)); an interval index is owed.
- The overlay table is still copied whole on the first write after a
  snapshot (O(o)); anchors copy m/64 pointers, then the chunks they touch.

## Decisions

- One sequencer per buffer and a rope, not a CRDT: Zed's model cost 16x an
  insert. No replicas, ever.
- Treap priorities come from one process-wide stream: per-tree seeds made
  appended one-run trees a spine.
- Category stickiness is a lookup the VM answers at an inheriting insert
  (`Inherit`), not a lowered value: GNU reads the plist at insert time.
- Step 2's `buffer-undo-list` view keeps `eq`: one cons per op, made the
  first time Lisp reads it and kept by op id, so a second read returns the
  same cells. A `setcar` or `setcdr` on a view cell is found by a header bit
  the view sets on its own cells (the collector's DIRTY bits are cleared by a
  collection): the write barrier queues the cell, and the view maps the
  queued writes back onto the log at commit.
