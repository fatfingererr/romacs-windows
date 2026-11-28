# crates/romacs-vm/src/table
A table's entries, colours and cards, and the owner heaps over them:
`crates/romacs-vm/src/table.rs` holds the table, `crates/romacs-vm/src/table/storage.rs`
its elements, `crates/romacs-vm/src/table/owner.rs` the owner heaps (`owner-heaps`).

## Boundary
- Every element is reached through `Storage`: one at a time by `at` and
  `at_mut` (and the `Index` impls on them), whole only through its `Deref`
  and the `Vec` methods it forwards. Nothing else names the `Vec`.
- With `owner-heaps`, a twin mutator's table holds a view of another
  table's elements. Whole-elements reads and length or address changes then
  assert, and a world image's capture and census refuse first
  (`Vm::tables_exclusive`).

## Contracts
- A view lives no longer than its master: the two count the views alive,
  `unshare` panics under a live one, and dropping the master ends the
  process.
- An exclusive storage, neither shared nor a view, is its `Vec` and one
  null pointer (`Storage::share`, out of line), with no `Drop` of its own:
  every accessor indexes the `Vec` as without the feature, and
  `store_parts` takes beta's block. Shared, the master's `Vec` is parked in
  the `Share` (`Storage::park`; the header moves, the buffer stays), so its
  own `vec`, like a view's, is empty and every access takes the cold path,
  where a table's reader check goes. A table's three storages park and
  unshare together; leaving shared mode needs zero live views.
- While a view lives, every element index is on one side, the master's,
  one view's, or nobody's to write, decided before any reference is formed
  (`view`'s `# Safety`). The caller assigns sides by the entry's heap.
- A card byte is set through `Storage::dirty`: shared, a set one is only
  read, so no card byte is written while a view lives.

## Hot paths (owner-heaps)
- A hot handler, or a `Table` helper a handler inlines, never makes a cold
  call that returns a value: the call makes the compiler save registers on
  every run of the handler, the cold path's or not (P1 F: `setcar` went from
  1 push to 6 and a 0x28 frame). A miss leaves by tail call for the slow
  handler the path already has (`sealed_call`, a `*_flagged` handler,
  `store_at_flagged`), as beta's bounds checks do; inline tests read
  `Table::inline_len`, `store_flags_inline`, `Storage::exclusive_len` and
  `exclusive_get`. A bounds panic is fine: it never returns.
- Check a new hot path on release binaries: its pushes, frame and calls in
  the disassembly, against the default build's.

## Unsafe sites (P1 of the owner-heaps first build)
No floor is recorded in the tree: `tools/lib/smells.py` holds undeclared
and undocumented sites to the merge-base, and `tools/lib/unsafe_census.py`
counts them. The module holds 16 against beta's 13. The new sites are
only these three, each declared with `UNSAFE(reason)` beside its `SAFETY:`:
- `Storage::at`, one block on its cold path: element I of the parked
  elements or a view through a raw pointer, its side the master's or
  nobody's to write by `view`'s contract.
- `Storage::at_mut`, one block on its cold path: element I, its side this
  storage's.
- `Storage::view`, an `unsafe fn`: its `# Safety` is the three-side split.

The 16th is beta's own `store_parts` block (unchecked card and colour),
kept for cost: the checked path measured +0.35% on keys-c. Both builds
take it while the table is exclusive; a shared one takes the checked path
(`store_parts_shared`). One assert of both bounds before checked accesses still costs
three compares a store to beta's one (+0.23% keys-c, +0.23% self-insert,
`entry_mut` 129 bytes to 86), so it was dropped. P1's later slices
add the twin's one call of `view` and the vouched `unsafe impl Sync`.
**All retire when the movable-Vm track lands** (s2-send's S5 and its
follow-ons), which makes the arena's payloads `Sync` by type: a twin then
shares the tables through safe references.
