# Measuring Depth

Every figure in this group comes from one harness: small Lisp programs with a depth or width N, each run in a child process of its own, bisected to the deepest N that still gives the right value. This page describes the harness and records every table, so that the numbers elsewhere can be traced.

## The harness

| Aspect | How |
| --- | --- |
| Isolation | Each try is a new process inside a Windows job object limiting memory to 1,536 MB, time to 60 s and kept output to 64 KB. A crash, a stack overflow or an exhausted job ends one try, never the harness or the machine |
| Classification | `ok` (the program printed `OK` and exited 0); `lisp-error` (a Lisp error); `stack-overflow` (exit `0xC00000FD`, or "stack overflow" reported); `memory` (exit `0xC0000017`, or an allocation failure reported); `timeout`; any other exit kept with its code. GNU 31.1's exit code 4294967295 (`-1`) is counted as an error, and as a C stack overflow when GNU reports "C stack overflow" |
| Search | N = 64, then multiplied by 4 until a failure or the cap of 2,000,000 (so "1,048,576, ok to the cap" means the last power reached succeeded); then bisection between the last success and the first failure until the gap is at most 8 or 2% of the success |
| Romacs, stack sizes | Four copies of the same command-line program (`romacs-vm --source`, the bare VM with its prelude), differing only in the main thread's stack reserve, set with `editbin /STACK`: **256 KiB** (a small worker thread), **1 MiB** (Windows's default), **8 MiB** (Linux's default) and **64 MiB** (the editor's evaluator thread). The program text arrives on standard input |
| Romacs, builds | The development build (workspace at opt-level 0, dependencies optimized) and the repository's `release` profile (thin LTO, 16 codegen units, the hybrid C runtime), each with line tables only |
| GNU Emacs | 31.1, the official Windows build (8 MiB main stack), `emacs --batch -Q -l PROGRAM` |
| Neomacs | 0.0.22, its Windows release (128 MiB main stack), `neomacs --batch -Q -l PROGRAM` |
| "Raised" probes | The same program after `(setq max-lisp-eval-depth 100000000)`, to see what lies under the counter |

**Precision.** A figure is the deepest success found, within the bisection's 2%: the true boundary lies between it and the first failure. So 16,192 stands for `NESTING_LIMIT` 16,384, 1,576 for `max-lisp-eval-depth` 1,600, 94 for the printer's 100 and 196 for `equal`'s 200; the probe programs also nest a level or two of their own around the measured form. Figures that differ by less than 2% are the same result.

## The probes

Each builds its form with a loop, so that only the measured operation nests.

| Probe | Program (N is substituted) |
| --- | --- |
| `read` | `(read (concat (make-string N ?\() (make-string N ?\))))` |
| `eval-progn` | `(eval (NEST N 7 'progn) t)`, where `NEST` builds `(progn (progn … 7))` |
| `eval-1+` | `(eval (1+ (1+ … 0)) t)`, N deep, checked to equal N |
| `macro-deep` | a macro whose expansion is an N-deep `1+` nest, evaluated |
| `lambda-body` | `(funcall (eval (list 'lambda nil NEST) t))`: a body N deep |
| `when-nest`, `let-nest` | `(when t (when t … 7))`, `(let ((a i)) (let … 7))`, N deep |
| `cond-wide` | `(cond ((eq 0 -1) 0) … (t 7))` with N clauses |
| `and-wide`, `or-wide` | `(and t t … t)`, `(or nil … nil t)` with N arguments |
| `recurse` | `(defun f (n) (if (= n 0) 0 (1+ (f (1- n)))))` called with N, the counter raised |
| `mapcar` | the same recursion through `mapcar`: Lisp → native → Lisp N times |
| `print`, `equal` | `prin1-to-string` and `equal` of an N-deep list |
| `gc` | a collection with an N-deep list alive |
| `quote-deep` | `(eval (list 'quote NEST) t)`: a constant N deep |
| `progn-wide`, `setq-wide`, `call-wide`, `letstar-wide` | N forms, pairs, arguments or bindings in one form |

## Before: development build, four stacks, and the references

| Probe | 256 KiB | 1 MiB | 8 MiB | 64 MiB | GNU 31.1 | Neomacs 0.0.22 |
| --- | --- | --- | --- | --- | --- | --- |
| `read` | 256 | 256 | 256 | 256 | 1,048,576 (cap) | 176,128, **stack overflow** |
| `eval-progn` | 928 | 1,156 | 3,952 | 16,960 | 1,576 | 1,576 |
| `eval-1+` | 928 | 1,156 | 2,800 | 11,584 | 1,576 | 1,576 |
| `macro-deep` | 928 | 1,156 | 2,800 | 11,584 | 1,576 | 1,576 |
| `lambda-body` | 928 | 1,156 | 2,800 | 11,584 | 1,576 | 1,576 |
| `cond-wide` | 2,104 | 2,200 | 3,472 | 14,464 | 1,048,576 (cap) | 1,048,576 (cap) |
| `and-wide` | 1,408 | | | 7,744, **stack overflow** at the memory limit | 1,048,576 (cap) | 1,048,576 (cap) |
| `or-wide` | 796 | | | 4,528, memory | 1,048,576 (cap) | 1,048,576 (cap) |
| `recurse` | 1,048,576 (cap) | 1,048,576 | 1,048,576 | 1,048,576 | 7,456 raised, **C stack overflow** | 692,224 raised, memory |
| `mapcar` | 753,664, memory | 753,664 | 753,664 | 753,664 | 5,056 raised, **C stack overflow** | 259,072 raised, memory |
| `print` | 94 | 94 | 94 | 94 | 196 | 196 |
| `equal` | 196 | 196 | 196 | 196 | 196 | 196 |
| `gc` | 1,048,576 (cap) | 1,048,576 | 1,048,576 | 1,048,576 | 1,048,576 | 1,048,576 |
| `quote-deep` | 1,048,576 (cap) | | | 1,048,576 | 1,048,576 | 1,048,576 |
| `progn-wide`, `setq-wide`, `call-wide` | 1,048,576 (cap) | | | 1,048,576 | 1,048,576 | 1,048,576 |
| `eval-progn`, raised | | | | | 28,672, **C stack overflow** | 1,048,576 (cap) |
| `eval-1+`, `macro-deep`, raised | | | | | 34,816, **C stack overflow** | 1,048,576 (cap) |

Blank cells were not run. Errors without a mark are Lisp errors: Romacs's "source nesting limit exceeded" or "native stack exhausted while compiling Lisp", GNU's and Neomacs's `excessive-lisp-nesting`.

**What the table says.** Romacs never crashed on a native stack overflow of its own but once: `and` of 7,744 arguments, where the `and` rewrite's copies (memory by the square of the width) exhausted memory and Windows could not commit the next stack page. Depth of a *form* depended on the stack: refused at 928 levels on 256 KiB and taken at 16,960 on 64 MiB, and below GNU's 1,576 on Windows's 1 MiB. Depth of *Lisp recursion* did not: a million calls on every stack, where GNU overflowed its C stack at 7,456.

## Before: optimized build

| Probe | 1 MiB | 64 MiB |
| --- | --- | --- |
| `eval-1+` | 1,216, then "source nesting limit exceeded" (the converter's room check) | 22,912, then "native stack exhausted while compiling Lisp" |
| `eval-progn` | 1,216 | 35,200 |
| `macro-deep`, `lambda-body` | 1,204 to 1,216 | 22,912 |
| `when-nest` | 1,216 | 1,576: `max-lisp-eval-depth`, since `when` is a Lisp macro |
| `let-nest` | 1,216 | 5,728, then memory past 1.5 GB |
| `cond-wide` | 4,864 | 32,512 |
| `and-wide` | 3,520 | 7,840, then memory; at 100,000 **the process ends**: "memory allocation of 2873312 bytes failed" |
| `or-wide` | 2,056 | 4,576, then memory |
| `quote-deep` | 1,048,576 (cap) | 1,048,576 (cap) |

The optimized build is not the development build with more room: optimized frames are smaller, so the same form went deeper (35,200 against 16,960), and the command line and the editor differed by a factor of about thirty.

## After: development build, four stacks

| Probe | 256 KiB | 1 MiB | 8 MiB | 64 MiB |
| --- | --- | --- | --- | --- |
| `read` | 256 | 256 | 256 | 256 |
| `eval-progn`, `eval-1+`, `macro-deep`, `lambda-body` | 16,192 | 16,192 | 16,192 | 16,192 |
| `cond-wide` | 692,224, memory | 692,224 | 692,224 | 692,224 |
| `and-wide`, `or-wide` | 1,048,576 (cap) | 1,048,576 | 1,048,576 | 1,048,576 |
| `recurse` | 1,048,576 (cap) | 1,048,576 | 1,048,576 | 1,048,576 |
| `mapcar` | 753,664, memory | 753,664 | 753,664 | 753,664 |
| `print` | 94 | 94 | 94 | 94 |
| `equal` | 196 | 196 | 196 | 196 |
| `quote-deep` | 1,048,576 (cap) | 1,048,576 | 1,048,576 | 1,048,576 |

Every column is identical: **the stack no longer decides anything**. Past 16,384 steps the error is `(error "source nesting limit exceeded")`.

## After: optimized build

| Probe | 1 MiB | 64 MiB |
| --- | --- | --- |
| `eval-1+`, `eval-progn`, `macro-deep`, `lambda-body` | 16,192 | 16,192 |
| `when-nest` | 1,576 (`max-lisp-eval-depth`) | 1,576 |
| `let-nest` | 5,728, then memory | 5,728, then memory |
| `cond-wide` | 692,224, memory | 692,224, memory |
| `and-wide`, `or-wide` | 1,048,576 (cap) | 1,048,576 (cap) |
| `quote-deep` | 1,048,576 (cap) | 1,048,576 (cap) |

## Wide forms, timed (optimized, 64 MiB)

| Form | Before | After |
| --- | --- | --- |
| `cond`, 10,000 clauses | 0.10 s | 0.07 s |
| `cond`, 30,000 | 0.31 s | 0.20 s |
| `cond`, 100,000 | refused after 0.48 s | 0.74 s |
| `cond`, 200,000 | refused after 0.73 s | 1.38 s |
| `and`, 100,000 | the process ends | 0.18 s |
| `and`, 1,000,000 | the process ends | 1.53 s |

## Peak memory at the limits

| Run | Peak working set |
| --- | --- |
| `eval-1+` at 16,192 levels, after, optimized, 64 MiB | 65 MB |
| `eval-1+` at 22,912 levels, before, optimized, 64 MiB | 88 MB |
| `let-nest` at 5,728 levels, before and after | about 1.53 GB: `let` copies its body at each level |
| `and-wide` at 7,840, before, optimized | about 1.5 GB |

---

<small>See more: [GNU Emacs mirror](https://github.com/emacs-mirror/emacs/tree/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798) `d12a1f9f` · [Neomacs](https://github.com/eval-exec/neomacs/tree/221bc13a4142737cafd8138ca108851645ea25c5) `221bc13a`</small>
