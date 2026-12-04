## Observable by a package

| # | mechanism | GNU | romacs | why |
|---|---|---|---|---|
| STORE-PROP-COALESCE | `insert-and-inherit` between adjacent equal `put-text-property` runs | `add_text_properties` leaves separate interval nodes for `[1, 2)` and `[2, 3)` even when their plists are equal (`front-sticky t`), so `insert-and-inherit` at 2 synthesizes `(front-sticky (key ...))` instead of retaining `(front-sticky t)` as GNU itself does when the same range `[1, 3)` was written in one call; a later `put-text-property` of `read-only t` at `2..3` then sees GNU's answer depend on hidden interval history (refusing insertion at 2 after one write, allowing it after two writes) | `romacs_store::Runs<PropSet<StoreVal>>` eagerly coalesces adjacent equal property sets into one run, so two writes over `[1, 2)` and `[2, 3)` behave identically to GNU's own one-write `[1, 3)` form (both retain `(front-sticky t)` and both refuse the subsequent `read-only` insertion with `text-read-only`) | coalesced runs are a core invariant of `romacs-store` for compact storage and O(log n) property/layout queries, and observable behaviour should not depend on hidden interval-split history | <!-- symbols: insert-and-inherit, put-text-property, add-text-properties, front-sticky, read-only -->

## STORE-PROP-COALESCE — Coalesced adjacent property runs behave as one interval

In pinned GNU, putting identical properties with `front-sticky t` on `1..2` and
`2..3` in two separate calls leaves an unmerged interval split at 2. That hidden
split makes `insert-and-inherit` at 2 synthesize a property-list `front-sticky`
(`(front-sticky (p) p 2)` or `(front-sticky (face) face bold)`), whereas writing
the exact same properties over `1..3` in one call retains `(front-sticky t ...)`.
If a later `put-text-property` puts `read-only t` on `2..3`, GNU's answer to
`(insert-and-inherit "Y")` at 2 depends purely on hidden interval history: GNU
allows the insertion after the two-write sequence, and refuses it with
`text-read-only` after the one-write sequence.

Romacs eagerly coalesces adjacent runs with identical property sets in
`romacs-store`, so both the two-write and one-write forms retain
`(front-sticky t ...)` and both match GNU's one-write behaviour (refusing the
insertion with `text-read-only`). Pinned by
`crates/romacs-vm/tests/annotations.rs` (`replay_live_gnu_annotation_m1_answers`,
case 32, and `store_prop_coalesce_two_write_matches_one_write_control`).
