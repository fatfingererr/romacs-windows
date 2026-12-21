# Verification

The change was checked at five layers: a test that holds the contract on four stack sizes, mutations that show the test catches each protection's removal, three independent reviews, the existing suites and corpora, and measurements of cost. The code changed twice after its first runs, each time after a review; the table at the end says which run saw which tree.

## The contract's own test

`nesting_decides_the_same_on_every_stack` (in `crates/romacs-vm/tests/eval_depth.rs`) runs one probe set on threads of **256 KiB, 1 MiB, 8 MiB and 64 MiB** in a child process (a stack overflow would end the process), asserts that every thread gives the same results, then checks the results:

| Probe | Expected |
| --- | --- |
| `eval` of a `1+` nest, a `progn` nest, a macro's expansion and a lambda's body, at 2,000, 8,000 and 16,000 levels | the value |
| the same at 16,385, 40,000 and 100,000 | `(error "source nesting limit exceeded")` |
| `cond` of 200,000 clauses | 7 |
| `cond` of 200,000 clauses with a dotted clause `(nil . x)` in the middle | 6 |
| `cond` of 200,000 clauses with a non-list clause in the middle, and first | `(wrong-type-argument listp 5)` |
| GNU's `cond` edges: `(cond (t 1) 5)`, `(cond (t . x))`, `(cond (t 3 . x))`, a single-test clause after a cut | `(1 nil 3 7)` |
| a function defined from a body 40,000 deep | refused as its lambda converts |
| `and`, `or` of 200,000 arguments | 8, 9 |
| a backquote template 10,000 deep | its length, 2 |
| a form that contains itself (`#1=(1+ #1#)`-like) | refused, not looping |
| a macro expander that asks for a collection, then returns an expansion 10,000 deep | 10,000 (the compile holds collection; the expansion converts and compiles) |
| a small form after all of them | 42 |

Unit tests in `eval_depth.rs` check the count on a 256 KiB thread: a compile that grows within its bound, a refused step that keeps the count (through `catch_unwind`), two forms side by side each three quarters of the limit (the first's steps must come back). Upstream's test `compiler_remaining_stack_guard_is_recoverable` keeps its name with a new body: a compile begun with little stack left now *grows* instead of refusing. The source cache's walks are tested on a 256 KiB thread with a 20,000-level form and a stamp at exactly 256 levels.

## Mutations

Each protection was taken out in turn, and the build tested again:

| Taken out | Result |
| --- | --- |
| Growth in datum conversion | the every-stack test fails (a small thread overflows) |
| Growth in the compiler | fails |
| Width by a loop | fails: `and`, `or`, `cond` back to depth, and memory by the square |
| `Drop for Form` | fails: a deep form's drop overflows a small thread |
| Growth in backquote's walk | fails |

## Reviews

| Review | When | Findings | Outcome |
| --- | --- | --- | --- |
| Design, read-only | before any production change | 0 Blocker, 2 High, 3 Medium, 5 Low | High: four walks over a form neither counted nor grown; dropping owner by owner unsound. Both taken: walks grown, `Drop for Form` in one place |
| Implementation, read-only | after the first implementation | 0 Blocker, 0 High, 5 Medium, Lows | taken: `cond` cut, upstream's lines restored where still true, unneeded growth reverted, two `expect` removed, text corrected; not changed: quit in compiler loops (measured, recorded) |
| The fixes, read-only | after the second round | 0 Blocker, 0 High, 1 Medium (plausible) | taken: the cache stamp's room sized by depth |

## Regressions

| Check | Result |
| --- | --- |
| `romacs-vm` unit tests (2,057) and integration tests (1,906) | no failure that the baseline's own runs did not have, by name |
| GNU's own ERT files for the forms changed (`backquote-tests`, `pcase-tests`, `subr-tests`, `eval-tests`, `fns-tests`, `cl-macs-tests`, `macroexp-tests`), on both optimized programs | identical test by test: 311 tests, 289 as expected, the same 15 unexpected and 7 skipped |
| Task 010's corpus of core-Lisp cases | 2,536 of 2,536 identical to the baseline: how each ended, its value, its output |
| Romacs's own Lisp suites for terminals, processes, agents, attach, remote, auto-save and saveplace (19 files), debug and optimized | identical test by test |
| Terminal (ConPTY) and launch tests in `romacs-vm-gui`; MCP, agent host and named-pipe tests | 121 and 113 passed, as before |
| Agent session scenarios on the optimized candidate (normal, killed, at work, tools, approvals, two sessions, unattached, replay, early) | 9 of 9 |
| `C-g` in the editor's window, six long workloads, optimized | 6 of 6 quit, candidate and baseline alike |
| Upstream alignment check | passes before and after; 38 more of upstream's lines replaced across the downstream, no file over its budget |
| Function length, `unwrap` and undocumented `unsafe` ratchet | no rise |

## Linux

The staged tree in WSL, upstream's optimized `gate` profile (no LTO), two build jobs:

| Tests | Result |
| --- | --- |
| `romacs-vm --lib`: `threaded::dispatch_tests`, `register_tests`, `eval_depth`, `source_cache::cache_tests`, `reader::parse` | 131 passed, 0 failed, including upstream's machine-code test `every_dispatch_is_a_jump` and the constant-native-stack call tests |
| `romacs-vm --test all`: `eval_depth::`, `panic_boundary::` | 28 passed, 0 failed: `nesting_decides_the_same_on_every_stack` gives the same answers on Linux's four stacks as on Windows's |

Found on the way, unrelated to this work: two downstream unit-test files (`prim/leaf/gnutls.rs`, `host/error.rs`) no longer compiled on Linux after an earlier alignment change; they were mended in the Linux copy only to run the tests above, and recorded as a follow-up.

## Cost

Optimized programs, taken in turn so that load weighs on both alike; medians of nine runs (ms unless stated):

| Row | Baseline | Candidate |
| --- | --- | --- |
| Batch start | 3,956 | 3,931 |
| Peak working set | 288.4 MB | 285.8 MB |
| Reading 3,000 definitions | 23.2 | 21.7 |
| Evaluating them | 140.8 | 137.2 |
| 2,000 `pcase` macro expansions | 354.4 | 348.2 |
| `(require 'org)` | 945.9 | 917.1 |
| A 3,000-clause `cond`, 5 times | 92.6 | **65.7** |
| A collection (90 samples, org loaded) | 27.72 | 26.91 |
| A 3,000-level nest evaluated, 5 times (90 samples) | 33.92 | **35.64 (+5%)** |

Ordinary work is unchanged within noise. Wide forms are faster. Deep forms cost about 5% more on tree 2, roughly 0.1 µs a level: not the source cache (neither program caches these forms), but the work added a level, read in the code and not profiled: a stack probe at every conversion level, the step count, and the drop loop.

The staged tree, measured again the same way: no ordinary row moves by 5% (peak working set −0.5%, evaluating definitions +1.5%, `(require 'org)` +0.2%, `pcase` expansions +1.1%), the wide `cond` 32% faster, deep forms +2.6% and collection +2.8% over 90 samples each. The machine changed speed during that run, so only medians are compared.

## Which tree each run used

| Tree | Changed from the one before | Runs |
| --- | --- | --- |
| 1, the first implementation | | the whole unit and integration suites, mutations, the corpus, the debug Lisp suites, terminal and MCP tests |
| 2, after the implementation review | the `cond` cut, upstream's cache walks restored, unneeded growth reverted, `discard` removed | every optimized run: probes, dispatch reading, loops, GNU ERT, benchmarks, optimized suites, scenarios, `C-g` |
| 3, the staged candidate `5f4b9915` | the cache stamp's room sized by depth, cond-edge probes, a smaller cache test | the affected unit and integration tests, alignment and ratchet checks; its own optimized build, and on it every optimized check again: dispatch reading, `loops.py` 22/22, `leaf.py` 46/46, GNU's 7 ERT files the same, Task 010's 2,536 cases the same, the 19 Lisp suites the same, the 9 scenarios pass, the benchmarks; and the Linux run below |

---

<small>See more: [Upstream `tests/eval_depth.rs`](https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/tests/eval_depth.rs) `a1abcc8d`</small>
