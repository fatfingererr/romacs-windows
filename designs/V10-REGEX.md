# V10: regex and search per call against GNU

Font-lock, every major mode and most packages run on the search
primitives. This note is the census of their cost per call against pinned
GNU (45b0f7699), the split of each into its parts, and the order of cuts.
The cuts go in the engine and the text layer, not in callers.

## Method

`rx.el` (lane scratch) runs one row's body N times in a byte-compiled loop
over a buffer holding `lisp/subr.el` (8,116 lines, undo off,
`case-fold-search` nil unless the row binds it). The figure is
instructions per call: the N=4000 run less the N=2000 run, divided by
2000, best of 3, minus the empty loop's own figure. GNU and Romacs run the
same file. Every row's value matches GNU's before it is measured.

Start points: P is line 4000, Q is the line beginning the next `(defun `,
and P2 is 20 lines past the next `defmacro`. From P the hits are at these
distances: a literal 11.9K characters, a class 296, an alternation 1.5K, a
backref 3.1K. Backward from P2: a literal 846, a class 336.

The split comes from gdb stepi of one loop iteration in each engine. It
runs from the row's primitive entry to its next entry, and each
instruction is charged to the innermost marked function: entry, pattern
cache, compile, syntax setup, quit polling, match, match data, replace.

## Census at 36600b730 (instructions per call)

| row | Romacs | GNU | ratio |
|---|---:|---:|---:|
| re-search-forward literal (11.9K chars) | 8,806 | 17,160 | 0.51 |
| re-search-forward [[:digit:]]+ (296) | 8,146 | 6,333 | 1.29 |
| re-search-forward alternation (1.5K) | 7,951 | 51,110 | 0.16 |
| re-search-forward backref (3.1K) | 50,400 | 90,009 | 0.56 |
| re-search-forward case-fold (11.9K) | 20,008 | 22,795 | 0.88 |
| re-search-forward bounded 500, hit | 8,444 | 6,477 | 1.30 |
| re-search-forward bounded 500, miss | 2,648 | 3,042 | 0.87 |
| re-search-backward literal (846) | 22,999 | 3,754 | 6.13 |
| re-search-backward [[:digit:]]+ (336) | 10,873 | 17,504 | 0.62 |
| re-search-backward alternation | 22,481 | 54,568 | 0.41 |
| re-search-backward case-fold | 14,849 | 7,499 | 1.98 |
| search-forward (11.9K) | 9,041 | 17,050 | 0.53 |
| looking-at, two groups | 9,713 | 6,490 | 1.50 |
| looking-at-p, same | 8,254 | 5,855 | 1.41 |
| looking-at-p "(" (no scan) | 2,450 | 1,002 | 2.45 |
| looking-at "[ \t]*(def" | 2,997 | 1,560 | 1.92 |
| string-match | 3,046 | 2,234 | 1.36 |
| string-match-p | 3,267 | 1,962 | 1.67 |
| string-match, 512 patterns in turn | 1,229 | 4,955 | 0.25 |
| string-match, 2048 patterns in turn | 89,116 | 5,062 | 17.6 |
| match-beginning | 290 | 36 | 8.1 |
| match-end | 348 | 42 | 8.3 |
| match-string | 6,474 | 990 | 6.5 |
| save-match-data | 20,594 | 29,346 | 0.70 |
| replace-match (with its looking-at) | 38,360 | 7,988 | 4.8 |
| replace-regexp-in-string, 60-char line | 226,502 | 131,299 | 1.73 |

Long scans already beat GNU: the literal, alternation and backref
searches. The gaps are in fixed per-call costs, in the backward literal
scan, in compiling a new pattern, and in match-data and replace work.

## Split of the gap rows (one iteration, gdb stepi)

| row | engine | total | entry | cache | syntax | quit | match | match data | replace | rest |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| looking-at-p "(" | R | 2,666 | 490 | 196 | 439 | 104 | 396 | 110 | | 931 |
| | G | 1,176 | 225 | 184 | 21 | | 306 | | | 440 |
| looking-at, groups | R | 9,996 | 516 | 215 | 1,699 | 881 | 4,218 | 1,789 | | 678 |
| | G | 6,663 | 715 | 207 | 21 | | 5,237 | | | 483 |
| string-match | R | 3,313 | 716 | | | 400 | 1,499 | 219 | | 479 |
| | G | 2,405 | 302 | 209 | 27 | | 1,426 | | | 441 |
| match-beginning | R | 564 | 101 | | | | | | | 463 |
| | G | 208 | | | | | | 21 | | 187 |
| replace-match | R | 34,343 | 640 | 198 | 1,513 | 104 | 465 | 605 | 12,646 | 18,172 |
| | G | 8,154 | 362 | 209 | 21 | | 497 | | 6,325 | 740 |
| re-search-backward literal | R | 23,304 | 641 | 194 | 439 | 104 | 18,859 | 1,848 | | 1,219 |
| | G | 3,926 | 172 | | | | 2,907 | 211 | | 636 |
| string-match, cold | R | 26,127 | 531 | 490 | 669 | 141 | 13,896 | 101 | | 10,299 |
| | G | 5,202 | 176 | 2,074 | 27 | | 677 | | | 2,248 |

The `rest` of cold string-match is mostly compiling: 9,690 against
GNU's 1,710. GNU's match data has no column of its own: set_search_regs is
inlined into the matcher.

What the split says:

1. **Quit polling.** The matcher polls the host at every backtrack site,
   as GNU's does. GNU's maybe_quit tests a flag; Romacs's probe reads
   thread locals and checks for a safepoint, an inspection and user
   signals, about 40 instructions a poll. One looking-at pays 881.
2. **Syntax setup.** Every buffer search builds a `VmSyntax`, which flattens
   the syntax table, clears a 128-slot memo and resolves the category
   table by name, even for a pattern that reads no syntax. It then reads
   classes through the memo and the char table: 439 for `"("` and 1,699
   for `\sw`/`\s_`.
3. **Match data.** Each register's byte offset becomes a character
   position by a rope lookup from the buffer's start: 1,789 for three
   registers.
4. **The accessors** go through the legacy kernel's dispatch:
   match-beginning is 564 against 208.
5. **The backward literal search** tries the matcher at each position
   (about 22 instructions a character); GNU scans for the literal.
6. **A cold pattern** compiles at five times GNU's cost, and its first
   search builds the lazy state (fastmap, DFA) at 13.9K. Past 1,024
   patterns, each new one also scans the whole cache to evict.
7. **replace-match** reads the matched text's case through the case
   tables, character by character, and allocates on every call. Its buffer
   edit pays for rope character counting.

## Order of cuts

1. Quit polling: poll the host one backtrack in many, a countdown in
   romacs-regex's host hook. A C-g still stops a pathological match within
   a bounded number of steps.
2. Syntax setup: build only what the pattern reads, and keep the table's
   view across searches of the same table.
3. Match data: place the registers relative to a known character position
   (point's) with a byte count over the window, in the text layer.
4. The accessors as defsubr leaves, as the point motion commands became
   (30717330d).
5. The backward literal: scan for the literal's bytes backward before
   entering the matcher.
6. Compiling: the cost of a cold pattern, and eviction without a full
   scan.
7. replace-match: its case reading and allocation; then re-measure
   replace-regexp-in-string, which is built on the rows above.

## Results

Landed: cuts 1 to 5, and the first part of 6 (the linear classifier's
epsilon-cycle check, one walk instead of one walk per op). Cut 4 became
threaded kernels for `match-beginning`/`match-end` (the `through!`
macro: no new unsafe sites) rather than leaves; anything but a fixnum
N >= 0 after a successful search falls to the primitive and its errors.
Cut 5 is general: an unfolded backward search whose candidates start
with one of 1-3 ASCII bytes finds them with memrchr.

The cold row now runs 400 and 800 distinct patterns, inside the cache's
1,024. A session over org, markdown, C, Python, sh, nix, YAML, Rust and
Elisp, with font-lock, imenu, syntax-ppss and which-function in each,
searched 704 distinct patterns (GNU, every search primitive advised), so
eviction is not on a real path and the cache stays as it is.

| row | before | after | GNU |
|---|---:|---:|---:|
| re-search-forward literal | 8,806 | 8,291 | 17,160 |
| re-search-forward [[:digit:]]+ | 8,146 | 7,341 | 6,333 |
| re-search-forward alternation | 7,951 | 7,146 | 51,110 |
| re-search-forward backref | 50,400 | 40,591 | 90,009 |
| re-search-forward case-fold | 20,008 | 19,394 | 22,795 |
| re-search-forward bounded, hit | 8,444 | 7,552 | 6,477 |
| re-search-forward bounded, miss | 2,648 | 2,165 | 3,042 |
| re-search-backward literal | 22,999 | 10,891 | 3,754 |
| re-search-backward [[:digit:]]+ | 10,873 | 10,387 | 17,504 |
| re-search-backward alternation | 22,481 | 9,401 | 54,568 |
| re-search-backward case-fold | 14,849 | 13,728 | 7,499 |
| search-forward | 9,041 | 8,809 | 17,050 |
| looking-at, two groups | 9,713 | 8,135 | 6,490 |
| looking-at-p, same | 8,254 | 7,379 | 5,855 |
| looking-at-p "(" | 2,450 | 1,967 | 1,002 |
| looking-at "[ \t]*(def" | 2,997 | 2,239 | 1,560 |
| string-match | 3,046 | 2,845 | 2,234 |
| string-match-p | 3,267 | 2,952 | 1,962 |
| string-match, cold (no eviction) | 27,701 | 19,106 | 5,053 |
| match-beginning | 290 | 122 | 36 |
| match-end | 348 | 99 | 42 |
| match-string | 6,474 | 6,629 | 990 |
| save-match-data | 20,594 | 20,654 | 29,346 |
| replace-match | 38,360 | 37,537 | 7,988 |
| replace-regexp-in-string | 226,502 | 217,958 | 131,299 |

Before is 36600b730, except the cold row, which is e1a87b6ce under the
new count. Rows near zero (the accessors) sit at the census's noise
floor of about 200; their figures are from runs of those rows alone.

What is left, from gdb steps of the after build:

- **Fixed entry** (looking-at-p "(": 1,487 stepped against GNU's 1,176).
  The regex part is at parity: match, cache lookup and position
  conversion 590 against GNU's 556. The rest is the VM's call path
  (`direct`, `trace_call`, late reads and writes, `ret`): about 700
  against GNU's exec_byte_code and funcall_subr at about 510. That is
  every primitive call's cost, not search's. The census's figure is
  higher than the step's because perf counts every thread.
- **A cold pattern** steps at 12.8K against GNU's 5.2K. The parser alone
  is 4.6K, against GNU's whole compile at 1.4K; then about 50
  allocations, the fastmap, the seal pass, and the lazy state its first
  search builds. Reaching GNU needs the compiler to emit in one pass with
  fewer post-passes: a rework of `compile/`, not a cut.
- **replace-match** steps at 17.2K. The rope edit and its byte and
  character conversions are about 6K, the case reading 2.2K and the
  annotations' edit 0.7K. In the census it is 37.5K: the rest is off
  the main thread, freeing replaced rope nodes. These are the text layer's
  and the allocator's.
- **match-string** is a string allocation and its freeing, the
  allocator's.
- **The backward literal** still enters the matcher at each candidate
  byte (28 for `defmacro` here); GNU searches the whole literal
  (Boyer-Moore). A backward memmem for patterns that are one literal
  would close it.
- **Case-folded searches** use the per-character folded loop until the
  scan is built; the backward one is twice GNU's.
