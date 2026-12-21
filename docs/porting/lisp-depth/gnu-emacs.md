# GNU Emacs: Depth and the C Stack

GNU Emacs is Romacs's behavioural reference. This page records how it bounds deep Lisp work, read from the source at mirror revision [`d12a1f9f`][gnu], and how its official Windows build (31.1) behaved under the same probes as Romacs. It was read for behaviour, not architecture: nothing of it is copied into Romacs.

**Revision note.** Romacs's tests pin GNU at `45b0f7699df36b3849edc3bdef37d4cb9e75b9ea`, a revision that is not on the public mirror (asked by hash from GitHub's `emacs-mirror` and from Savannah: "not our ref"). `d12a1f9f` is the revision of the GNU files kept beside the downstream checkout for reference; every claim below is about that tree.

## In short

1. GNU keeps **explicit, heap-grown stacks** for the reader (`rdstack`), the printer (`prstack`), the print-circle pre-pass (`ppstack`) and GC marking (`mark_stk`). None has a depth limit.
2. The evaluator, C-to-Lisp calls, `equal`, macro expansion and the byte compiler recurse on the **C stack** (or in Lisp). **One counter** guards them: `lisp_eval_depth` against `max-lisp-eval-depth`, default 1,600.
3. A real C stack overflow is **handled after the fault**: a signal handler on an alternate stack (POSIX) or an unhandled-exception filter (Windows) jumps back to the command loop. Lisp cannot catch it, and it is fatal during garbage collection.

## Reader

`read0` is one iterative function: there is no `read1` at this revision. The syntactic context lives in `enum read_entry_type` ([lread.c 3572–3590][l3572]); entries sit in one static stack, `rdstack` ([lread.c 3622–3629][l3622]), grown by `xpalloc` with no maximum ([lread.c 3686–3701][l3686]). An opening token pushes an entry and jumps back to `read_obj`; after each complete object a `while` loop appends or pops ([lread.c 4263–4374][l4263]). A nonlocal exit cuts the stack back through an unwind entry ([lread.c 3734–3736][l3734]), so nested `read0` calls are safe. GC marks the live entries ([lread.c 3631–3664][l3631]).

The one C recursion left is `substitute_object_recurse` ([lread.c 4398–4474][l4398]), used when a `#N=` label names a non-cons object: it recurses on vector slots, on car **and cdr**, and on string property lists, with no depth counter. The reader never touches `lisp_eval_depth`. `load` refuses a file loaded more than three times recursively ([lread.c 1308–1316][l1308]): a counter, not a stack check.

## Evaluator and the counter

`eval_sub` ([eval.c 2584–2801][e2584]) recurses on the C stack: subr arguments, macro expansions and lambda bodies each nest another `eval_sub`. The counter rises in exactly three places:

| Site | Increment and check | Error |
| --- | --- | --- |
| `eval_sub` | [eval.c 2604–2610][e2604], after `maybe_quit` and `maybe_gc` | `(excessive-lisp-nesting DEPTH)` |
| `Ffuncall` | [eval.c 3196–3202][e3196] | `(excessive-lisp-nesting DEPTH)` |
| bytecode `Bcall` | [bytecode.c 783–789][b783] | plain `error`, "Lisp nesting exceeds \`max-lisp-eval-depth'", no depth datum |

Only conses count in `eval_sub`; symbols and self-evaluating objects return first. The default is 1,600 ([eval.c 4424–4432][e4424]), whose docstring says the limit exists "to catch infinite recursions for you before they cause actual stack overflow in C, which would be fatal for Emacs". The condition `excessive-lisp-nesting` has the parents `recursion-error` and `error` ([data.c 4184–4190][d4184]). The depth is not decremented before signalling; `unwind_to_catch` restores the catcher's saved depth ([eval.c 1458][e1458]).

**The reserve.** `lisp-eval-depth-reserve` (200) lends depth to the debugger (+200), to each matching `handler-bind` handler (+200) and to `signal-hook-function` (+20) through `max_ensure_room`, given back by an unwind entry ([eval.c 254–291][e254], [1964–1976][e1964], [2011–2026][e2011]). `condition-case` handlers get no reserve: they run after the unwind, at the catcher's depth.

**The specpdl** (bindings, unwind entries, backtrace frames) is a heap array grown by `xpalloc` ([eval.c 2565–2580][e2565]); `max-specpdl-size` survives only as an obsolete variable "now without effect".

## Byte code

Each thread has one fixed 4 MiB byte-code stack (`BC_STACK_SIZE`, [bytecode.c 328–337][b328]); a frame that would pass its end signals plain `(error "Bytecode stack overflow")` ([bytecode.c 510–515][b510]). A lexical byte-code function calling another lexical byte-code function through `Bcall` reuses the same C activation by `goto setup_frame` ([bytecode.c 805–817][b805]). Anything else (subrs including `funcall`, `apply` and `mapcar`, aliases, dynamic-binding byte code, interpreted closures, native-compiled functions) starts a new C activation ([bytecode.c 820–824][b820]).

## C stack overflow

| Platform | Mechanism |
| --- | --- |
| POSIX | a 64 KiB alternate signal stack; `handle_sigsegv` ([sysdep.c 1915–1943][s1915]) is fatal during GC or off the main thread, otherwise `siglongjmp (return_to_command_loop, 1)` if the fault lies within 1/256 of the stack size beyond the known stack top ([sysdep.c 1863–1910][s1863]) |
| Windows | `my_exception_handler`, installed with `SetUnhandledExceptionFilter`, rewrites the instruction pointer to `stack_overflow_handler` on `EXCEPTION_STACK_OVERFLOW` ([w32fns.c 12099–12124][w12099]); that handler terminates during GC, else long-jumps to the command loop, with `__builtin_longjmp` on Win64 because MinGW64's `longjmp` crashes there ([w32fns.c 12077–12089][w12077]); `_resetstkoflw` re-arms the guard page ([w32fns.c 12057–12075][w12057]) |

The jump does not go through `signal_or_quit`: no Lisp handler sees it. Batch byte compilation turns the recovery off, "Better crash loudly than attempting to recover from undefined behavior" ([bytecomp.el 5749–5752][bc5749]). There is no proactive C stack check in the evaluator, reader, printer or `equal`. On Windows `setrlimit` always fails and `getrlimit` reports the committed stack ([w32heap.c 484–552][wh484]); the official Windows build has an 8 MiB main-thread stack.

## Nonlocal exits

Handlers are a malloc'd chain of `struct handler` with a `sys_jmp_buf` and the depth, specpdl index and bytecode frame to restore ([lisp.h 3775–3871][lh3775]). `unwind_to_catch` ([eval.c 1422–1462][e1422]) runs **every cleanup before the jump**, while the C stack is still at its deepest, then restores `lisp_eval_depth` and long-jumps: every C frame in between is skipped with nothing run for it.

## Printer, `equal`, hashing, copying

| Function | Mechanism | Limit |
| --- | --- | --- |
| `print_object` ([print.c 2269–2843][p2269]) | iterative over `prstack`; a few C recursions remain (backquote forms, text properties) | with `print-circle` nil, nesting 200: `(error "Apparently circular structure being printed")` ([print.c 2285–2289][p2285]); with it t, none |
| `print_preprocess` | explicit `ppstack` ([print.c 1431–1514][p1431]) | none |
| `equal` (`internal_equal_1`, [fns.c 2860–3023][f2860]) | C recursion on cars and slots, a loop on cdrs, an `eq` hash table of pairs past depth 10 | past 200: `(error "Stack overflow in equal")` ([fns.c 2865–2869][f2865]) |
| `value<` | C recursion with a depth budget | 200: "Maximum depth exceeded in comparison" ([fns.c 3116–3119][f3116]) |
| `sxhash` | bounded recursion | depth 3, length 7 ([fns.c 5338–5343][f5338]); never signals |
| `copy-sequence`, `copy-alist` | loops | `circular-list` on a cycle |
| `copy-tree` | Lisp ([subr.el 1002–1028][su1002]) | `max-lisp-eval-depth` |

## Garbage collection

`process_mark_stack` ([alloc.c 6513–6766][a6513]) is depth-first over an explicit `mark_stk` "for most common object types"; buffers, frames, windows, char-tables, overlays and interval trees still recurse in C. Roots include the specpdl, the bytecode stack, the read stack and a **conservative scan of the C stack** (`mark_c_stack`, `mark_memory`, [alloc.c 5027–5260][a5027]). A C stack overflow during GC is fatal on both platforms.

## Byte compiler and macro expansion

Both are Lisp, bounded only by `max-lisp-eval-depth`. `byte-compile-form` recurses once per nested form; `and` and `or` compile through functions that call themselves once per argument, so a long `and` costs one level per argument even though the comment says "We use tail recursion" ([bytecomp.el 4747–4784][bc4747]). `macroexp--accumulate` walks long form lists with `while` because recursion "results in excessively deep recursion for very long input forms" ([macroexp.el 60–93][m60]), and `backquote-list*` is special-cased because it "generates exceedingly deep expansions from relatively shallow input forms" ([macroexp.el 425–431][m425]).

## Measured: GNU Emacs 31.1 for Windows

The same probes as Romacs ([Measuring Depth](/porting/lisp-depth/measurements)), run as `emacs --batch -Q -l`:

| Probe | Default | With `max-lisp-eval-depth` raised to 100,000,000 |
| --- | --- | --- |
| Reading nested lists | 1,048,576 (the probe's cap) | — |
| `eval` of a nest (`progn`, `1+`, a macro's expansion, a lambda's body) | 1,576, then `excessive-lisp-nesting` | 28,672 to 34,816, then a **C stack overflow**, back to top level |
| `cond`, `and`, `or` with a million clauses or arguments | taken | taken |
| A function calling itself | — | 7,456, then a C stack overflow |
| `mapcar` reentering Lisp | — | 5,056, then a C stack overflow |
| Printing nested lists | 196, then the circular-structure error | the same |
| `equal` of nested lists | 196, then "Stack overflow in equal" | the same |

The figures are the probe's deepest success; each probe program adds a few levels of its own.

---

<small>See more: [GNU Emacs mirror][gnu] `d12a1f9f`</small>

[gnu]: https://github.com/emacs-mirror/emacs/tree/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798
[l3572]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L3572-L3590
[l3622]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L3622-L3629
[l3686]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L3686-L3701
[l4263]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L4263-L4374
[l3734]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L3734-L3736
[l3631]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L3631-L3664
[l4398]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L4398-L4474
[l1308]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L1308-L1316
[e2584]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L2584-L2801
[e2604]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L2604-L2610
[e3196]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L3196-L3202
[b783]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/bytecode.c#L783-L789
[e4424]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L4424-L4432
[d4184]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/data.c#L4184-L4190
[e1458]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L1458
[e254]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L254-L291
[e1964]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L1964-L1976
[e2011]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L2011-L2026
[e2565]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L2565-L2580
[b328]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/bytecode.c#L328-L337
[b510]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/bytecode.c#L510-L515
[b805]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/bytecode.c#L805-L817
[b820]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/bytecode.c#L820-L824
[s1915]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/sysdep.c#L1915-L1943
[s1863]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/sysdep.c#L1863-L1910
[w12099]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/w32fns.c#L12099-L12124
[w12077]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/w32fns.c#L12077-L12089
[w12057]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/w32fns.c#L12057-L12075
[bc5749]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/lisp/emacs-lisp/bytecomp.el#L5749-L5752
[wh484]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/w32heap.c#L484-L552
[lh3775]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lisp.h#L3775-L3871
[e1422]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L1422-L1462
[p2269]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/print.c#L2269-L2843
[p2285]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/print.c#L2285-L2289
[p1431]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/print.c#L1431-L1514
[f2860]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/fns.c#L2860-L3023
[f2865]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/fns.c#L2865-L2869
[f3116]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/fns.c#L3116-L3119
[f5338]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/fns.c#L5338-L5343
[su1002]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/lisp/subr.el#L1002-L1028
[a6513]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/alloc.c#L6513-L6766
[a5027]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/alloc.c#L5027-L5260
[bc4747]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/lisp/emacs-lisp/bytecomp.el#L4747-L4784
[m60]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/lisp/emacs-lisp/macroexp.el#L60-L93
[m425]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/lisp/emacs-lisp/macroexp.el#L425-L431
