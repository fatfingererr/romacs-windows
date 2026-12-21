# Neomacs: Depth and the Native Stack

Neomacs is the second reference: an Emacs Lisp machine written in Rust, like Romacs. This page records how it bounds deep Lisp work, read from the source at [`221bc13a`][neo] (a sparse copy: no `lisp/` tree and no `neovm-worker` source), and how its Windows release 0.0.22 behaved under the same probes as Romacs.

## In short

Neomacs did **not** remove native recursion. It keeps Rust recursion in the tree-walking evaluator, the reader, the printer and `equal`; it counts evaluation depth GNU's way; and it moves the evaluator's recursion onto fresh heap stack segments with **sampled** `stacker` probes. Only bytecode-to-bytecode calls of one common shape are truly iterative, on an explicit frame vector. Its collector, by contrast, is a worklist over precise roots and never scans the native stack.

## Reader

Recursive descent with no depth field and no stack probe ([`value_reader/mod.rs` 1094–1155][r1094], [1814–1875][r1814]): `(` calls `read_list`, which calls `read_form` for each element ([1964–2040][r1964]); list *length* is a loop, *nesting* is recursion. A search for `maybe_grow`, `stacker` and `remaining_stack` in the reader and printer finds nothing. Only the outer `load` is wrapped in a probe, once per file ([`load/mod.rs` 2606–2613][ld2606]), which does not protect a deep form inside the file. Some helper walks became worklists after an issue noted that recursion "could exhaust the evaluator stack" ([`reader/mod.rs` 1085–1140][lr1085]).

## Evaluator

`eval_sub` → `eval_cons_dispatch` → `eval_cons_form` → special forms or `apply_lambda` → `eval_sub` again ([`tree_walk.rs` 110–216][tw110]): plain recursion, no trampolines or continuations.

**The counter.** `max-lisp-eval-depth` 1,600 and `lisp-eval-depth-reserve` 200 ([`construct.rs` 1611–1612][c1611]); one `Context::depth` shared by evaluation, `funcall` and bytecode `Bcall`; one increment and compare a level ([`tree_walk.rs` 258–266][tw258]); `excessive-lisp-nesting` with the depth as data ([`tree_walk.rs` 274–317][tw274]).

**Sampled growth.** A probe runs at depth 16 and then every 16th level, with a 128 KiB red zone and 2 MiB segments ([`eval/mod.rs` 321–326][em321]). The probe, `maybe_grow_tracking_jit_limit` ([`native_stack.rs` 117–181][ns117]), measures the stack consumed between two samples and raises the reserve to `max(red_zone, 1 MiB) + 2 × interval`. Its design note explains why: a fixed 128 KiB zone let **debug builds cross the guard page between samples** ([`native_stack.rs` 57–75][ns57]). Growth runs `stacker::grow` inside `catch_unwind` and restores the JIT stack limit on every exit. Rust-entered calls (`funcall`, `apply`, `mapcar`-style callbacks, sort and assoc predicates) take the same probe.

## Bytecode

Dispatch is a `match` on a decoded `Op` inside a loop ([`bytecode/vm.rs` 6202][vm6202], [7096][vm7096]): no handler table, no tail-call threading. `Op::Call` to an *admitted* bytecode callee increments depth, charges the bytecode stack, pushes an `InterpreterFrame` and continues the outer loop ([`vm.rs` 7606–7741][vm7606]): no Rust frame. The comment states the purpose: GNU recurses on the C stack "at the cost of overflowing that stack on deep Lisp recursion, which is exactly what this iterative driver exists to prevent" ([`vm.rs` 1787–1791][vm1787]). Admission is narrow: env-less, no `&rest`, parameters on the stack, verified code ([`vm.rs` 5121–5197][vm5121]); every other call recurses through Rust ([`vm.rs` 7743–7754][vm7743]). GNU's 4 MiB bytecode stack is modelled as a byte budget, not as native stack, so `Bytecode stack overflow` comes at the same depth in every tier ([`vm.rs` 2922–3042][vm2922]). Cranelift JIT leaves recurse natively, guarded by an entry check that falls back to the interpreter below 1 MiB left.

## Native-stack provisions

| Mechanism | Value |
| --- | --- |
| Sampled `stacker` probes in evaluation and bytecode entry | from depth 16, every 16; reserve at least 1 MiB, adaptive; segments of 2 MiB |
| `stacker::maybe_grow` per loaded file and at loadup | 128 KiB red zone, 2 MiB segment |
| Windows main-thread stack, by linker flag ([`build.rs` 270–272][b270]) | `/STACK:134217728` (128 MiB) |
| GUI evaluator thread | 64 MiB |
| Raise `RLIMIT_STACK` (Unix) | 128 MiB, capped by real room |

No overflow is recovered: on Unix a genuine guard-page hit reaches Rust std's stack-overflow detector. Neomacs's `.cargo/config.toml` says "Conservative GC scans the main thread stack, so we avoid stacker::maybe_grow"; the comment is stale, as the identical comment in Romacs is.

## Printer, `equal`, hashing

| Function | Mechanism | Limit |
| --- | --- | --- |
| Printer ([`print/mod.rs` 1891–3127][pr1891]) | recursive Rust; list length a loop with a Brent-style cycle check | with `print-circle` nil, 200: the circular-structure error; with it t, **none and no probe** |
| `equal` ([`value/mod.rs` 5674–5760][v5674]) | recursion on cars, a loop on cdrs, a pair set past depth 10 | 200: "Stack overflow in equal" |
| `sxhash` for `equal` tables | bounded | depth 3, length 7, GNU's |
| `copy-keymap` | recursive | silent cut-off at 100 |

## Collection and destruction

Marking drains a gray worklist; a cons spine is walked in a loop ([`gc/mark_sweep.rs` 2720–2735][gc2720]). Roots are enumerated from explicit stacks ([`eval/gc_pacing.rs` 199–330][gp199]): VM root frames, temporaries, the bytecode buffer, condition stack, specpdl, suspended threads and in-flight non-local exits; Rust-held values use scoped shadow stacks and RAII root scopes. "Rooting is precise and does not scan the Rust stack." Objects are arena slots of one-word `Copy` values with no `Drop`, so freeing a deep structure never recurses; the one recursive Rust tree, `HashKey`, has an iterative `Drop` ([`value/mod.rs` 2467–2483][v2467]).

## Measured: Neomacs 0.0.22 for Windows

The same probes as Romacs, run as `neomacs --batch -Q -l`:

| Probe | Default | With `max-lisp-eval-depth` raised |
| --- | --- | --- |
| Reading nested lists | **176,128, then the process crashed on a native stack overflow** | — |
| `eval` of a nest | 1,576, then `excessive-lisp-nesting` | 1,048,576 (the cap): its stack grows on the heap |
| `cond`, `and`, `or`, a million wide | taken | taken |
| A function calling itself | — | 692,224, then memory |
| `mapcar` reentering Lisp | — | 259,072, then memory |
| Printing, `equal` | 196, then GNU's errors | the same |

## What this says for Romacs

1. "Grow the stack on the heap" works only where a probe sits; the unprobed reader is where Neomacs crashed.
2. A sampled probe needs a reserve that covers the stack used between samples; a fixed red zone failed in Neomacs's debug builds. Romacs probes at **every** level instead, which costs a stack-pointer read a level and needs no adaptive reserve.
3. A limit modelled as a budget (Neomacs's bytecode stack) is the same in every tier and on every system; a limit that is the stack left is not. That is the principle the [Count-and-Grow Design](/porting/lisp-depth/design) applies to form depth.
4. Precise roots from explicit stacks are what make stack switching safe for the collector. Romacs had them already.

---

<small>See more: [Neomacs][neo] `221bc13a`</small>

[neo]: https://github.com/eval-exec/neomacs/tree/221bc13a4142737cafd8138ca108851645ea25c5
[r1094]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/value_reader/mod.rs#L1094-L1155
[r1814]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/value_reader/mod.rs#L1814-L1875
[r1964]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/value_reader/mod.rs#L1964-L2040
[ld2606]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/lisp/load/mod.rs#L2606-L2613
[lr1085]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/lisp/reader/mod.rs#L1085-L1140
[tw110]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/tree_walk.rs#L110-L216
[c1611]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/construct.rs#L1611-L1612
[tw258]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/tree_walk.rs#L258-L266
[tw274]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/tree_walk.rs#L274-L317
[em321]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/mod.rs#L321-L326
[ns117]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/native_stack.rs#L117-L181
[ns57]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/native_stack.rs#L57-L75
[vm6202]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L6202
[vm7096]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L7096
[vm7606]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L7606-L7741
[vm1787]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L1787-L1791
[vm5121]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L5121-L5197
[vm7743]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L7743-L7754
[vm2922]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L2922-L3042
[b270]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neomacs/build.rs#L270-L272
[pr1891]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/lisp/print/mod.rs#L1891-L3127
[v5674]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-value/src/value/mod.rs#L5674-L5760
[gc2720]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-value/src/tagged/gc/mark_sweep.rs#L2720-L2735
[gp199]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/gc_pacing.rs#L199-L330
[v2467]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-value/src/value/mod.rs#L2467-L2483
