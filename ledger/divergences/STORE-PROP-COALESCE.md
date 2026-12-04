## Observable by a package

| # | mechanism | GNU | romacs | why |
|---|---|---|---|---|
| STORE-PROP-COALESCE | `insert-and-inherit` between adjacent equal `put-text-property` runs | `add_text_properties` leaves separate interval nodes for `[1, 2)` and `[2, 3)` even when their plists are equal (`front-sticky t p 2`), so `insert-and-inherit` at 2 synthesizes `(front-sticky (p) p 2)` instead of retaining `(front-sticky t p 2)` as it does inside a single `[1, 3)` interval | `romacs_store::Runs<PropSet<StoreVal>>` eagerly coalesces adjacent equal property sets into one run, so `insert-and-inherit` at 2 retains `(front-sticky t p 2)` identically to a single `[1, 3)` write | coalesced runs are a core invariant of `romacs-store` for compact storage and O(log n) property/layout queries; both forms give identical stickiness for `p` | <!-- symbols: insert-and-inherit, put-text-property, add-text-properties, front-sticky -->

## STORE-PROP-COALESCE — Coalesced adjacent property runs behave as one interval

In pinned GNU, putting `(p 2 front-sticky t)` on `1..2` and `2..3` in two
separate calls leaves an unmerged interval split at 2, causing
`insert-and-inherit` at 2 to produce `(front-sticky (p) p 2)` (whereas putting
the same properties on `1..3` in one call produces `(front-sticky t p 2)`).
Romacs coalesces adjacent runs with identical property sets in `romacs-store`,
so both produce `(front-sticky t p 2)`. Pinned by
`crates/romacs-vm/tests/annotations.rs` (`replay_live_gnu_annotation_m1_answers`,
case 32).
