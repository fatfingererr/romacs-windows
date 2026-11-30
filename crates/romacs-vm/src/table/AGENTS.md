# crates/romacs-vm/src/table
A table's entries, colours and cards, and the owner heaps over them:
`crates/romacs-vm/src/table.rs` holds the table, `crates/romacs-vm/src/table/storage.rs`
its elements, `crates/romacs-vm/src/table/owner.rs` the owner heaps (`owner-heaps`).

## Boundary
- Every element is reached through `Storage`: one at a time by `at` and
  `at_mut` (and the `Index` impls on them), whole only through its `Deref`
  and the `Vec` methods it forwards. Nothing else names the `Vec`.

## Contracts
- A card's bits are set through `Storage::set` (`FRESH` by a handout),
  but for every store's `STORED`, written in `store_parts`.

## Hot paths
- A hot handler, or a helper it inlines, makes no cold call that returns a
  value: a miss leaves by tail call for its slow handler. Inline tests read
  `Table::inline_len`, `inline_get` and `store_flags_inline`.

## Unsafe sites
`store_parts`' unchecked card and colour are kept for cost: the checked path
measured +0.35% on keys-c, and one assert of both bounds +0.23%.
