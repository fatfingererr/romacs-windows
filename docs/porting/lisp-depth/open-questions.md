# Limits and Open Questions

What the count-and-grow work deliberately left as it was, what it found along the way, and what remains to decide. Each item states what was measured; none is a defect of the candidate as reviewed.

## Decisions pending review

| Question | Facts | Recommendation |
| --- | --- | --- |
| Keep `NESTING_LIMIT` at 16,384, or raise it | the optimized editor took 22,912 levels of a call and 35,200 of `progn` before; 32,768 would cover the call figure at twice the worst-case segment memory (some 256 MiB committed in a development build at the limit) | keep: ten times GNU's interpreted depth, and the same everywhere |
| Offer the change upstream | the problem is not Windows's alone: a 256 KiB thread on Linux refused at 928 levels before | yes, with the probes and the every-stack test |

## Quit does not reach the compiler's own loops

`C-g` reaches the evaluator and the Lisp the compiler runs (macro expanders), but not the compiler's own loops, upstream's neither. Before, a very wide form was refused or ended the process quickly; now it compiles: 1.38 s for a 200,000-clause `cond` and 1.53 s for a 1,000,000-argument `and` in an optimized build, with `C-g` unheard. Such forms are generated, never written. Romacs's rules count a block of the main VM past a second as a defect, so this is recorded for the Alpha: one quit poll in the compile step, designed with upstream's single quit path. Adding a second quit mechanism inside a compile that holds collection was judged outside this work.

## `let` copies its body at every level

Upstream's rewrite of `let` copies the remaining body at each level, so a `let` nested N deep takes memory by the square of N: 5,728 levels reach 1.5 GB in both builds. The optimized editor's 64 MiB thread reached the same point before; what is new is that a small stack no longer cuts it short. Where the count would stop it (some 5,800 levels at about three steps a level) was not measured: the probes' 1.5 GB job ended it first. Recorded, not changed: it is upstream's code.

## A `cond` with many dotted clauses

`expr_cond_cut` copies the clauses after each cut, and upstream's `flow::cond` copies them again, so the cost grows as the number of dotted or non-list clauses times the width. A form with thousands of such clauses in a width of tens of thousands would cost on the order of 10⁸ node copies; the baseline refused such widths outright, and no real code writes them. A cleaner fix gives the loop itself (`expr_cond` in `node/control.rs`) GNU's dotted and non-list arms; it changes upstream's builder and is left for upstream.

## The lazy compile's deferral is untested

A function body compiled lazily defers a refused part to its first call, which compiles it in parts, still counted. This is read in the loader, not tested: every form found that takes more compile steps than conversion levels (`let`, `let*`, which copy their bodies) reaches 1.5 GB before the step count, and a body 40,000 deep is refused earlier, when its lambda converts.

## `C-g` during a timer, seen once

While testing interruption in the editor's window, a loop run from a timer with `inhibit-quit` bound to nil was not stopped by `C-g` within 20 seconds, where the same loops run as commands stopped in about a second. GNU would stop it. Unrelated to stack depth and seen on the candidate only; to be looked at on its own.

## Dispatch is bounded by inspection, not by a test

See [Optimized Dispatch on Windows](/porting/lisp-depth/optimized-dispatch): on Linux upstream's machine-code test holds the bound and passes; on Windows the bound holds for the optimized programs read, and the candidate's build already showed the optimizer turning two jumps into calls. A Windows port of upstream's machine-code test would make the bound a test there too.

## The pinned GNU oracle cannot be had

Romacs's oracle tests pin GNU Emacs at `45b0f7699df36b3849edc3bdef37d4cb9e75b9ea`, which no public mirror serves; the test harness refuses any other revision by design, and moving the pin is upstream's re-baselining. So about 455 tests that wait for a GNU answer stay waiting, unchanged by this work, and this study used GNU 31.1 for Windows and the source at `d12a1f9f` instead. A GNU reference built natively for Windows (MSYS2 is available on the development machine), and whether to pin it, is a task of its own.

## Limits kept below GNU's

| Limit | Romacs | GNU |
| --- | --- | --- |
| Reading nested lists | 256 | none |
| Printing nested lists | 100, whatever `print-circle` | 200 with `print-circle` nil, none with it t |

Both are upstream's policy limits, the same on every platform, and recorded as divergences. Raising either is a compatibility question for its own change.

## Linux

Run: the staged tree's tests pass in WSL in the optimized `gate` profile, 131 unit and 28 integration tests, including upstream's machine-code dispatch test and the every-stack test ([Verification](/porting/lisp-depth/verification)). The run found that two downstream unit-test files (`prim/leaf/gnutls.rs`, `host/error.rs`) had stopped compiling on Linux after an earlier alignment change: two lines, a follow-up of its own.

---

<small>See more: [Upstream `node/control.rs`](https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/node/control.rs) `a1abcc8d` · [Upstream `expand/flow.rs`](https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/expand/flow.rs) `a1abcc8d`</small>
