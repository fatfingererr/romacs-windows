## Observable by a package

| # | mechanism | GNU | romacs | why |
|---|---|---|---|---|
| STORE-RECODE-PROPS | Text properties when `set-buffer-multibyte` t joins a unibyte text's bytes into characters | `set_intervals_multibyte_1` (`src/intervals.c`) works down the interval tree, rounding each child's split point forward to a character boundary within bounds its parent has already adjusted. A subtree left with no length is deleted whole; a node whose children take up all its length (its own part rounded away) takes a child's plist and that child goes, so what the text after it ends up with depends on the tree's shape: from unibyte `01234` C3 A9 `x`, with `lead` on 1..7 and `continuation` on 7..8, `x` gets `continuation` | Each decoded character keeps the properties of its first byte, and a byte that joins a character gives its properties to nothing (`recode` in `crates/romacs-store/src/apply.rs`): `x` keeps the none it had | GNU's outcome follows its tree's balance, not the text. The store keeps runs, not GNU's interval tree, and a rule that depends only on the text is one a package can rely on | <!-- symbols: set-buffer-multibyte, text-properties-at, get-text-property -->

## STORE-RECODE-PROPS — decoding gives a continuation byte's properties to nothing

The pinned GNU (`45b0f7699df3`) agrees with the store's rule for
`é`, `xéy`, `あ`, `\200é`, `éx` and `abcdefghあx` with properties
split across the joined bytes. It differs where a node's own part is
rounded away and the node inherits a child's plist; a subtree rounded to
nothing is deleted whole, and the store agrees there. From unibyte `01234` C3 A9 `x` with
`lead` on positions 1..7 and `continuation` on 7..8, then
`(set-buffer-multibyte t)`, `(get-text-property 7 'probe)` gives
`continuation`, and likewise for `x` in `ab` C3 A9 `xy` with `lead` on
1..4 and `continuation` on 4..5. The store gives nil for both.
Matching GNU would mean reproducing its interval tree's balance.
Pinned by `crates/romacs-store/tests/gnu_semantics.rs`
(`a_decoded_characters_continuation_properties_do_not_leak`; the cases
where GNU agrees are in
`decoding_keeps_the_properties_of_a_characters_first_byte`).
