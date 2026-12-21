# Lisp Nesting Depth

How deeply a Lisp form may nest, and how wide it may be, is a resource question with a semantic answer. This group records the native-Windows study of that question: where Romacs spends native stack, how GNU Emacs and Neomacs answer the same question, what was measured on all three, and the design that makes the answer the same on every thread, build and operating system.

**The problem in one sentence.** Before this work, whether Romacs accepted a deeply nested form depended on how much native stack the running thread happened to have: the same `(1+ (1+ … 0))` was refused at 1,216 levels by the optimized command-line program on Windows's 1 MiB main thread and accepted to 22,912 levels by the optimized editor's 64 MiB evaluator thread, and a wide `and` could end the whole process.

**The answer in one sentence.** A datum becoming a compiler form, and every compile step, are now counted against one constant, `NESTING_LIMIT` (16,384); the native stack grows on heap segments wherever it is short; width is compiled by a loop; a form is dropped by a loop. The same form therefore gives the same value, or the same catchable `(error "source nesting limit exceeded")`, everywhere.

## Status

| | |
| --- | --- |
| Base | Upstream Romacs v0.3.0 [`a1abcc8d`][v030] with the Windows port and the signed terminal work, downstream commit `1321fd4ccac237d5cecead484452e4f496f4b6cd` |
| Candidate | Two unsigned downstream commits ending at `0d89782531023ec494d94e117a880b7c0dc01789`, tree `5f4b99150a00bab57efdb1f9d0b478de1052a9b0` |
| State | At the owner's review gate, 21 December 2026. **Not published**: the candidate commits are not on any public remote, so this group cites them by hash only. Upstream, GNU Emacs and Neomacs citations are permalinks |
| Scope | `crates/romacs-vm` only: 13 production files (+288/−162 lines), 4 test files, one divergence-ledger entry. No new package, no new `unsafe`, no new thread, no new interpreter or collector |

## Reading path

1. [Where Romacs Spends Native Stack](/porting/lisp-depth/runtime-paths): the fourteen paths through which a Lisp program can consume native stack, and which of them depended on the thread.
2. [GNU Emacs](/porting/lisp-depth/gnu-emacs): the C reference: one counter, heap stacks for reader and printer, recovery after a C stack overflow.
3. [Neomacs](/porting/lisp-depth/neomacs): the Rust reference: recursion kept, stack grown on the heap by sampled probes, one iterative bytecode path.
4. [Three Engines Compared](/porting/lisp-depth/comparison): mechanism by mechanism, and whether each engine meets the problems Romacs had.
5. [Measuring Depth](/porting/lisp-depth/measurements): the probe harness and every table: debug and optimized, four stack sizes, GNU 31.1 and Neomacs 0.0.22.
6. [The Nesting Resource Contract](/porting/lisp-depth/resource-contract): which limit governs which operation, and why 16,384.
7. [Count-and-Grow Design](/porting/lisp-depth/design): the mechanism, with the code that implements it, and what it replaced.
8. [Optimized Dispatch on Windows](/porting/lisp-depth/optimized-dispatch): the bound on native stack in optimized threaded code, read from the machine code.
9. [Verification](/porting/lisp-depth/verification): tests, mutations, reviews, corpora, performance and interruption.
10. [Limits and Open Questions](/porting/lisp-depth/open-questions): what this work deliberately left, and what it found along the way.

## Terms

| Term | Meaning here |
| --- | --- |
| Depth | How many levels a form nests: `(f (f (f x)))` is three deep |
| Width | How many operands or clauses one form has: an `and` of 100,000 arguments is wide, not deep |
| Datum conversion | Turning a Lisp value (what `read` returned, or what a macro expanded to) into the compiler's `Form` tree |
| Compile step | One recursive call of the compiler over a form (`Vm::expr`, `Vm::expr_value`). A plain call costs one step a level; a form the compiler rewrites costs more |
| Red zone | The native stack a step requires to be free before it runs in place |
| Segment | A block of heap memory `stacker` switches to as stack when less than the red zone is left; on Windows a fiber's stack, committed whole |
| Policy limit | A fixed, documented, catchable limit chosen by Romacs, the same everywhere |
| Emergency guard | A refusal before the native stack runs out, kept only as defence; no ordinary input of a supported depth reaches one |

## Key numbers

| Probe (optimized build) | Before: 1 MiB thread | Before: 64 MiB thread | After: every thread |
| --- | --- | --- | --- |
| `eval` of a `1+` nest | 1,216 | 22,912 | 16,192 |
| `eval` of a `progn` nest | 1,216 | 35,200 | 16,192 |
| `cond`, wide | 4,864 clauses | 32,512 | 692,224 before the 1.5 GB probe limit |
| `and`, wide | 3,520 arguments | 7,840, then memory; 100,000 ended the process | a million in 1.53 s |
| GNU Emacs 31.1, `eval` of a `1+` nest | 1,576 (`excessive-lisp-nesting`) | | |

16,192 is the limit as the probes' bisection finds it, to within 2% ([Measuring Depth](/porting/lisp-depth/measurements)).

---

<small>See more: [Upstream Romacs v0.3.0][v030] `a1abcc8d` · [GNU Emacs mirror][gnu] `d12a1f9f` · [Neomacs][neo] `221bc13a`</small>

[v030]: https://github.com/romacs-org/romacs/tree/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c
[gnu]: https://github.com/emacs-mirror/emacs/tree/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798
[neo]: https://github.com/eval-exec/neomacs/tree/221bc13a4142737cafd8138ca108851645ea25c5
