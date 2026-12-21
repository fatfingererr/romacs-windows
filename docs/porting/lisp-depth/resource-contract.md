# The Nesting Resource Contract

A deep or wide form must meet the same answer wherever it runs. The contract below says which limit governs each operation, what a program sees past it, and how each is tested. Every number in it is the same on every platform, thread and build: that sameness *is* the contract.

## Four kinds of limit

| Kind | What it is | Examples |
| --- | --- | --- |
| **GNU's language limits** | limits GNU Emacs defines and Lisp programs rely on | `max-lisp-eval-depth` (1,600; Lisp calls), `equal` 200, printing 200 with `print-circle` nil, `sxhash` depth 3 and length 7 |
| **Romacs's policy limits** | fixed constants where GNU has none, or where Romacs compiles what GNU interprets; documented and catchable | the reader's 256, the printer's 100, top-level macro expansion's 128, `NESTING_LIMIT` 16,384 |
| **Memory** | what the operation allocates; ends in a memory error or the process's own allocation failure, never in a stack overflow | width of `cond`, `and`, `or`; Lisp recursion with the counter raised |
| **Emergency native guards** | a refusal before the native stack runs out, kept only as defence | the engine's native floor, the 128 KiB `NATIVE_STACK_HEADROOM`, "native stack exhausted while compiling Lisp" where a thread's stack bound is unknown |

No ordinary input of a supported depth may reach an emergency guard. Before this work, ordinary input did: the converter's and the compiler's guards *were* the limit.

## The operations

| # | Operation | Contract | GNU | Romacs before | Tested by |
| --- | --- | --- | --- | --- | --- |
| 1 | Reading nested lists, vectors, quotes | 256 levels; past it `(invalid-read-syntax "reader nesting limit exceeded at byte N")` | none (a heap stack) | the same | upstream's reader tests; probes |
| 2 | A datum becoming a form (`eval`, a macro's expansion, a loaded form) | **16,384 levels**; past it `(error "source nesting limit exceeded")` | no limit of its own; evaluating counts each level against `max-lisp-eval-depth` | the stack left decided: 928 to 16,960 levels (debug), 1,216 to 35,200 (optimized) | `nesting_decides_the_same_on_every_stack`; probes |
| 3 | Compiling a form | **16,384 nested compile steps**: a plain call is a step a level; a form the compiler rewrites takes more. Past it the same error. Inside a function body compiled lazily, a refusal defers the rest of the body to its first call, which compiles it in parts, still counted (read in the loader, not tested: see [Limits and Open Questions](/porting/lisp-depth/open-questions)) | the byte compiler is Lisp: `max-lisp-eval-depth` | a 9 MiB allowance, then the stack left | the same test; mutations |
| 3a | Width: `cond` clauses, `and` and `or` arguments | **no limit but memory**, as GNU | none | made into depth (796 `or` arguments on 256 KiB) and memory by the square (1.5 GB at 7,744 `and` arguments); 100,000 ended the optimized process | wide probes, with dotted and non-list `cond` clauses in the middle and first |
| 4 | Top-level macro expansion | 128 nested expansions, `(error "top-level macro expansion limit exceeded")` | `max-lisp-eval-depth` | 128, or fewer when room was short | existing tests |
| 5 | Lisp calling Lisp | `max-lisp-eval-depth`, `excessive-lisp-nesting` | the same | the same; explicit frames, a million deep on the heap | probes |
| 6 | Lisp → native → Lisp | `max-lisp-eval-depth`, then memory | the same counter, then a C stack overflow | a new engine, on a fresh segment when short | probes |
| 7 | Printing | 100 levels, `(error "print nesting limit exceeded")` | 200 with `print-circle` nil, "Apparently circular structure being printed"; none with it t | 100 | existing tests |
| 8 | `equal`, `sxhash`, `copy-tree` | GNU's | | GNU's | probes |
| 9 | Collection | memory | | worklist | probes |
| 10 | Dropping a compiler form | by a loop, whatever its depth | | a loop for the compiler's own forms only | Rust tests on a small thread; mutation |
| 11 | Dispatch in optimized code | native stack bounded by a constant, whatever the program runs | | Windows: a poll's return every 512 ticks | machine code read; long loops |
| 12 | Quit | `C-g` reaches the evaluator and the Lisp the compiler runs (macro expanders); **the compiler's and converter's own loops do not poll** | | the same | GUI interruption run; widest forms timed |

## Why 16,384

- **It is per-step and per-level, not per call.** A form the compiler rewrites spends several steps a level, so the reach in source levels depends on the form: a plain call reaches 16,384 levels, `when` would reach about 5,460 if `max-lisp-eval-depth` did not stop its Lisp-level expansion first at 1,576.
- **It is ten times GNU's interpreted depth** (1,600) and above what GNU's byte compiler compiles before the same counter stops it.
- **It covers what the development editor took before**: 11,584 levels of a call and 16,960 of `progn` on its 64 MiB thread, rounded to a power of two.
- **It is lower than what the optimized editor took before**: 22,912 levels of a call, 35,200 of `progn`, measured after the implementation. So forms 16,385 to 22,912 (or 35,200) deep that the optimized editor accepted are now refused; the 1 MiB command line, which refused past 1,216, now takes thirteen times more. No Lisp source is written that deep; a program may build such a form. Raising the limit to 32,768 would cover the optimized editor's old reach for calls, at twice the worst-case segment memory.
- **Its cost is bounded and measured.** Some 6 KiB of native stack a step in a development build: about 96 MiB of frames at the worst, on segments given back as the walk returns. Windows commits each 2 MiB segment whole and uses it down to the red zone, about 128 MiB committed at the worst.
- **Tying it to `max-lisp-eval-depth` was rejected**: that would refuse unevaluated deep branches GNU never counts, and would grow without bound when a program raises the counter for deep recursion.

## Intentional divergences from GNU

| Divergence | Since | Recorded |
| --- | --- | --- |
| Reading limited to 256 levels | upstream | upstream's own test calls it a documented boundary, "not claimed as GNU parity" |
| Printing limited to 100 levels, whatever `print-circle` | upstream | a divergence for its own change (a message other code may read) |
| Form depth limited to 16,384 compile steps, `(error "source nesting limit exceeded")` | this work | the downstream divergence ledger entry for evaluation depth, updated |
| Wide `cond`, `and`, `or`: no divergence any more | this work | |

---

<small>See more: [Upstream `eval_depth.rs`](https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/eval_depth.rs) `a1abcc8d` · [GNU `eval.c`](https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c) `d12a1f9f`</small>
