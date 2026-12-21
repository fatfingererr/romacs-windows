# Three Engines Compared

GNU Emacs, Neomacs and Romacs answer "how deep may Lisp go" with three different architectures. This page sets them side by side, mechanism by mechanism, then asks of each the questions that mattered for Romacs on Windows. Sources: [GNU Emacs](/porting/lisp-depth/gnu-emacs), [Neomacs](/porting/lisp-depth/neomacs), [Where Romacs Spends Native Stack](/porting/lisp-depth/runtime-paths); figures from [Measuring Depth](/porting/lisp-depth/measurements).

## Architectures in one line each

| Engine | Answer |
| --- | --- |
| GNU Emacs (C) | One counter (`max-lisp-eval-depth`) over C recursion; heap stacks where recursion was removed (reader, printer, marking); a C stack overflow caught after the fault and turned into a jump to top level |
| Neomacs (Rust) | GNU's counter over Rust recursion; the native stack grown on the heap by sampled `stacker` probes; one iterative bytecode path |
| Romacs v0.3.0 | Compile first, then run: explicit VM frames for Lisp calls, precise roots, a reader with a policy limit; but **form** depth, through conversion and compilation, left to the native stack |
| Romacs after this work | The same, with form depth held to a constant (`NESTING_LIMIT`) and the native stack grown at every level, so the stack only follows the count |

## Mechanism by mechanism

| Operation | GNU Emacs | Neomacs | Romacs before | Romacs after |
| --- | --- | --- | --- | --- |
| Reading nested lists | iterative over a heap stack; no limit | recursive Rust; no limit, no probe | recursive Rust, grown; **256**, `reader nesting limit exceeded` | unchanged |
| A deep form evaluated | `eval_sub` recursion; each level counts against 1,600 | recursion with the same counter, sampled growth | converted, then compiled, both recursive Rust; **the stack left decided** | **counted to 16,384**, grown at every level |
| Width (`cond`, `and`, `or`) | loops in `Fcond`, `Fand`, `For` | loops | on the form path an `if` chain as deep as wide | a loop on every path |
| Macro expansion | Lisp recursion, the counter | the same | top level: 128 nested, or fewer if the stack was short | counter unchanged; room check kept as an emergency |
| Lisp calling Lisp | C recursion; lexical bytecode-to-bytecode in one C activation | Rust recursion; one bytecode call shape iterative | **explicit VM frames**, the counter; the stack is a floor only | unchanged |
| Lisp → native → Lisp | a new C activation | Rust recursion, sampled growth | a new engine on a fresh segment when below 256 KiB | unchanged |
| Bindings, unwinding | heap specpdl; `longjmp` after running cleanups | `Vec` specpdl; `Result` | explicit frames; an `Escape` returned | unchanged |
| Native stack overflow | caught after the fault; fatal in GC; not catchable from Lisp | not recovered | refused before it happens by guards that the stack left could trigger in ordinary use | guards kept, ordinary input never reaches them |
| Printing | heap stack; 200 with `print-circle` nil, none with t | recursive; the same 200; with t no limit and no probe | recursive; **100** whatever `print-circle` | unchanged (a recorded divergence) |
| `equal` | C recursion; 200 | the same | the same, 200 | unchanged |
| `sxhash` | depth 3, length 7 | the same | the same | unchanged |
| GC marking | explicit stack, some C recursion; conservative C stack scan | worklist; precise roots | worklist; precise roots; no stack scanned | unchanged |
| Freeing deep structures | sweep | arena sweep; one iterative `Drop` | sweep for Lisp objects; compiler forms dropped recursively unless `discard`ed | every form dropped by a loop |
| Dispatch | `switch`/computed-goto loop in one C function | a `match` loop | handlers that hand on by tail call; on Windows a poll every 512 ticks returns to the driver | unchanged; bound read from the optimized machine code |

## Do GNU and Neomacs meet the problems Romacs had?

| Problem in Romacs | GNU Emacs 31.1 | Neomacs 0.0.22 |
| --- | --- | --- |
| Form depth decided by the native stack | **No**: its counter decides at 1,576. Raised, its C stack overflows at 28,672 to 34,816 levels and it returns to top level | **No**: the same counter. Raised, it takes a million: its stack grows on the heap |
| Width made into depth | No: a million `cond` clauses or `and` arguments | No |
| A wide `and` ending the process | No | No |
| Reading limited | No limit | No limit, but **its reader crashes on a stack overflow at 176,128 levels** |
| Printing below 200 | No: 200 | No: 200 |
| Lisp recursion and reentry exhausting the stack | **Yes, with the counter raised**: a C stack overflow at 7,456 calls and 5,056 `mapcar` reentries | No: memory at 692,224 and 259,072 |

So the first three problems were Romacs's own; neither reference has them, because in both a *counter* decides form depth, not the stack. Romacs's reading limit is a fixed policy, safer than Neomacs's unprobed recursion and below GNU's none. On Lisp recursion Romacs already did better than both: explicit frames reached 1,048,576 calls on every stack tried.

## What was taken, and what was not

| From | Taken | Not taken, and why |
| --- | --- | --- |
| GNU | The semantics: one constant decides depth, the same on every thread; width is never depth; `Fcond`'s handling of dotted and non-list clauses; `equal`'s and `sxhash`'s limits | The C-stack architecture and recovery after the fault: Romacs refuses before the fault and never needs a non-local jump out of Rust |
| GNU | The value 1,600 as a *reference point* | As Romacs's limit: forms are compiled, not interpreted, and the editor already took ten times that |
| Neomacs | Growth on heap segments with `stacker`, already used by Romacs's reader | Sampled probes: Romacs probes at every step and conversion level, so no adaptive reserve is needed; and growth alone, without a count, would only move the limit to memory |
| Neomacs | The budget principle of its bytecode stack: a limit that is a number, not the stack left | An iterative bytecode driver: Romacs's Lisp calls were already explicit frames |
| Neither | | Larger thread stacks as the fix: they move where the limit falls, not what decides it |

---

<small>See more: [GNU Emacs mirror](https://github.com/emacs-mirror/emacs/tree/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798) `d12a1f9f` · [Neomacs](https://github.com/eval-exec/neomacs/tree/221bc13a4142737cafd8138ca108851645ea25c5) `221bc13a` · [Upstream Romacs v0.3.0](https://github.com/romacs-org/romacs/tree/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c) `a1abcc8d`</small>
