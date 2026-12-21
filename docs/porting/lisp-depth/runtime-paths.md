# Where Romacs Spends Native Stack

Romacs compiles every form before it runs it. Native stack is spent wherever a step of that pipeline, or the code it produces, recurses in Rust. This page maps the paths on upstream v0.3.0 with the Windows port, and states the bound each had before and after the count-and-grow change.

## How a form runs

1. **Reading.** Text becomes a Lisp datum (`reader/parse.rs`, `form_inner`).
2. **Datum conversion.** The datum becomes a compiler `Form` (`reader/mod.rs`, `datum_form`), or the compiler reads it in place (the *node path*, `node.rs`, `expr_value`).
3. **Macro expansion.** Macros expand on the way; an expander written in Lisp runs in a new engine.
4. **Compilation.** The compiler (`compile.rs`, `expr`) lowers the form to threaded code.
5. **Execution.** Threaded code runs in `threaded/`: each instruction's handler hands on to the next by a tail call. Lisp calling Lisp pushes an explicit VM frame (`mutator_rest.frames`); only a call that goes through native code and back (a primitive that calls Lisp, `load`, `eval`, a macro expander) starts another engine on the native stack.

Two consequences shape everything below. First, **Lisp recursion is not native recursion**: a function calling itself a million times costs heap, not stack. Second, **every form passes through Rust recursion twice** before it runs, once to convert and once to compile, so the depth of a *form*, unlike the depth of a *call chain*, was a native-stack question.

## The fourteen paths

| # | Path | Where | Made of | Bound before | Same on every thread before? | After |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | Reader | [`reader/parse.rs`][parse] | recursive Rust, `stacker::maybe_grow` (512 KiB red zone, 2 MiB segments) | 256 levels, `(invalid-read-syntax "reader nesting limit exceeded at byte N")` | yes | unchanged: upstream's documented policy limit |
| 2 | Datum to `Form` | [`reader/mod.rs`][readermod] `datum_form` | recursive Rust; grown to 256 levels; past that no growth, and `native_stack_room` (128 KiB left) decided | "source nesting limit exceeded" | **no**: 928 levels on 256 KiB, 1,156 on 1 MiB, 3,952 on 8 MiB, 16,960 on 64 MiB (debug) | counted to 16,384, grown at every level |
| 3 | Macro expansion | `expand.rs`, [`loader/toplevel.rs`][toplevel] | in the compiler, Lisp through a new engine; at top level a loop with a counter and a room check | 128 nested top-level expansions, or fewer when room was short | no, at top level | counter unchanged; the room check stays as an emergency guard |
| 4 | Compiler traversal | [`compile.rs`][compile] `expr`, [`node.rs`][node] `expr_value` | recursive Rust; segments while a downstream allowance lasted (up to 9 MiB below where the compile began), then the room left decided | "native stack exhausted while compiling Lisp" | **no**: 2,800 levels on 8 MiB, 11,584 on 64 MiB (debug) | counted to 16,384 steps, grown at every step |
| 4a | Width made into depth | [`expand/flow.rs`][flow] `cond`, `and_or` on the `Form` path | a `cond` of N clauses became N nested `if`s; an `and` or `or` of N arguments the same, copying the remaining arguments at each level | as path 4 | no: a `cond` of 2,104 clauses on 256 KiB, 14,464 on 64 MiB; `and`/`or` memory grew with the square of the width | a loop, as the node path already did ([`node/control.rs`][control] `expr_cond`, `short_circuit`) |
| 5 | Byte compilation | GNU's `bytecomp.el`, run as Lisp | Lisp recursion | `max-lisp-eval-depth` | yes | unchanged |
| 6 | VM dispatch | `threaded/` | handlers hand on by tail call; on Windows a poll every 512 ticks returns to the driver | by the poll and by the tail calls | to verify on an optimized build | verified by reading the optimized machine code; see [Optimized Dispatch on Windows](/porting/lisp-depth/optimized-dispatch) |
| 7 | Lisp call frames | [`threaded/frames.rs`][frames] | explicit VM frames; `depth_room` checks the counter, then a native floor | `max-lisp-eval-depth`, then `excessive-lisp-nesting` | yes: 1,048,576 calls deep in about 439 MB of heap on every stack tried | unchanged |
| 8 | Dynamic and lexical binding | frames and registers | explicit | memory | yes | unchanged |
| 9 | Nonlocal exits | `threaded/unwind.rs` | an `Escape` returned through the engine | none | yes | unchanged |
| 10 | Native primitive calls | `prims/`, `prim/leaf/` | a leaf runs and returns; a primitive that calls Lisp returns a continuation | none | yes | unchanged |
| 11 | Lisp → native → Lisp | [`threaded/entry.rs`][entry] `execute_entry` | a new engine on the native stack, on a fresh 2 MiB segment when less than 256 KiB is left | `max-lisp-eval-depth`, then memory | yes: `mapcar` recursion 753,664 deep on every stack, then the 1.5 GB probe limit | unchanged |
| 12 | GC roots and tracing | `gc/`, `handle.rs`, `brand.rs` | precise roots; marking by worklist; no native stack scanned | none | yes: a list 1,048,576 deep collected everywhere | unchanged |
| 13 | Printing | [`eval_data/print_body.rs`][print] | recursive Rust | 100 levels, "print nesting limit exceeded" | yes | unchanged: a recorded divergence from GNU (200) |
| 13 | `equal` | [`hash/equal.rs`][equal] | recursion on car, loop on cdr, a pair table past depth 10 | 200, "Stack overflow in equal" (GNU's own) | yes | unchanged |
| 13 | `sxhash` | `hash/keys.rs` | depth 3, length 7 (GNU's) | | yes | unchanged |
| 13 | `copy-tree` | `lisp/subr.el` | Lisp | `max-lisp-eval-depth` | yes | unchanged |
| 13 | `Form` clone, literal | `repr.rs` `Clone`, `eval_depth::grown`, `data.rs` | recursive Rust, grown without limit | the form's depth | yes | unchanged; bounded now because paths 2 and 4 bound the depth |
| 13 | `Form` drop | [`repr.rs`][repr] | a loop for forms the compiler made (`discard`); **plain recursive drop for every other form** | the form's depth | unchecked | every form drops by a loop (`Drop for Form`) |
| 13 | Walks over a form | backquote's `process` (`expand.rs`), the source cache's `contains_identity`, `collect_symbols`, `form_json` (`source_cache.rs`), the pane header's `humanise_mode_name` | recursive Rust, no growth | the form's depth | unchecked | grown a level at a time; the cache stamps no form deeper than 256 |
| 14 | Quit and polling | `threaded/poll.rs`, `quit/poll.rs` | the engine polls every `POLL_TICKS`; Rust loops call `native_poll` | | yes | unchanged; the compiler's own loops still do not poll |

**Emergency guards, which stay.** The engine's native floor (`depth_room_cold`, `poll_resume`), the 128 KiB `NATIVE_STACK_HEADROOM` of [`eval_depth.rs`][evaldepth], the top-level expansion room check, and "native stack exhausted while compiling Lisp" where a thread's stack bound is unknown. With paths 2, 3 and 4 governed by counters, they no longer decide an ordinary input.

**Already right before this work.** The reader's growth, datum conversion to 256 levels, the evaluator's explicit frames, the collector's worklist and precise roots, and reentry's fresh segments. None of them failed in any probe; none crashed.

## What was actually wrong

1. **Paths 2, 4 and 4a**: whether a form was accepted depended on the native stack left on the thread that ran it.
2. **Path 6**: on Windows the bound on native stack in optimized code rested on a poll's return and on the compiler emitting `jmp` between handlers; it had not been checked on the v0.3.0 build.
3. **Path 13, drops and walks**: harmless while paths 2 and 4 stopped forms early, unsafe once a fixed limit of 16,384 lets deep forms through on a small thread.
4. **Not native-stack problems, but limits below GNU's**: reading (256 against none) and printing (100 against 200). The same on every platform; recorded, not changed.

---

<small>See more: [Upstream `romacs-vm` sources][vmsrc] `a1abcc8d`</small>

[vmsrc]: https://github.com/romacs-org/romacs/tree/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src
[parse]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/reader/parse.rs
[readermod]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/reader/mod.rs
[toplevel]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/loader/toplevel.rs
[compile]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/compile.rs
[node]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/node.rs
[flow]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/expand/flow.rs
[control]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/node/control.rs
[frames]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/threaded/frames.rs
[entry]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/threaded/entry.rs
[print]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/eval_data/print_body.rs
[equal]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/hash/equal.rs
[repr]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/repr.rs
[evaldepth]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/eval_depth.rs
