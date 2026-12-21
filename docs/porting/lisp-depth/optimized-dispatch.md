# Optimized Dispatch on Windows

The count-and-grow design bounds the stack spent *before* code runs. The stack spent *while* it runs depends on how threaded code hands on from one instruction to the next, and that is decided by the optimizer. A passing debug test is no evidence here: only the machine code of an optimized program is. This page records how the bound was established for the Windows optimized build, and what it still rests on.

## How the interpreter hands on

A handler is `fn(engine, registers, instruction)`. It hands on to the next instruction by a tail call through that instruction's handler slot. Emitted as `jmp`, the handler's frame is gone before the next runs; emitted as `call`, it stays until the run returns. Two Windows facts matter:

- **Win64 passes four arguments in registers**, System V six. A handler that passes its work to a helper of five or six arguments must `call` it on Windows. A loop of a million such calls once ran out of any stack (the "Win64 tail calls leak stack" defect, seen only in optimized builds).
- **The downstream fix (T-DIST-1), Windows only**: every poll returns through all kept frames to the driver (`lend.rs`, `after_poll`), which resumes the instruction; polls come every `POLL_TICKS` = 512 ticks on Windows (10,000 elsewhere); and a native call counts as a tick (`native_tick`), because it may keep a frame.

```rust
// threaded/lend.rs (downstream)
pub(super) const POLL_TICKS: i64 = if cfg!(windows) { 512 } else { 10_000 };

pub(super) fn native_tick(e: &mut Engine<'_>) {
    if cfg!(windows) { e.budget -= 1; }
}
```

## Reading the machine code

The optimized programs: the repository's `release` profile (thin LTO, 16 codegen units), the hybrid C runtime, line tables kept for names. A script disassembles the whole `romacs-vm-gui.exe` with `dumpbin /DISASM`, finds every indirect transfer through a handler slot, classifies it as `jmp` or `call`, measures each function's prologue (pushes and `sub rsp`), and names addresses from the PDB through Windows's `dbghelp` (`SymFromAddr`).

| | Baseline (v0.3.0 + Windows) | Candidate |
| --- | --- | --- |
| Instructions read | 9,777,220 | 9,771,420 |
| Hand-overs by `jmp` | 95 | 95 |
| Hand-overs by `call` | 2, both outside the interpreter (`piper::Reader::poll_available`, `std` `read_to_end`): indirect calls of another kind that match the pattern | the same 2 |
| Interpreter functions that hand on | 77; largest frame 208 bytes (`closures::enter_closure_slow`) | 77; the same |
| Interpreter functions **called** though they hand on | 2: `calls::enter_resolved` from `calls::resolve_entry` (caller frame 224 bytes); `closures::t2_enter_closure` from `continuation::t2_dispatch` (160 bytes) | **4**: those two, and `calls::invoke_out` called from `calls::invoke_full` (112 bytes) and `calls::direct_generic` (96 bytes) |

Upstream's own machine-code test allows exactly the baseline's two as known breaks. The staged tree, built again after the last review's fixes, reads the same as the candidate: 95 hand-overs by `jmp`, the same two false matches, the same four paths that keep a frame, the largest 224 bytes.

**The candidate's two new calls.** This work does not touch `threaded/`. Yet in the candidate's optimized build, `invoke_full` and `direct_generic` *call* `invoke_out`, where the baseline jumped, although `invoke_out`'s own comment says it is out of line precisely so that those slow paths reach it by a tail call. Thin LTO of a changed crate made a different choice in code nobody edited. This is exactly the fragility a machine-code check exists to catch, observed in practice.

## The bound

1. **Every plain hand-over between instructions is a `jmp`**, read above: a straight run of instructions keeps no frame.
2. **A frame stays only on the called paths** (two in the baseline, four in the candidate). Each goes on to enter a Lisp frame or to call native code. Entering a frame spends a tick (`budget -= 1` in `closures.rs`, `continuation.rs`, `calls.rs`), and on Windows so does a native call (`native_tick`, from `primitives.rs` and `trace.rs`): `invoke_out` ends in `invoke`, which ends in one or the other. The largest kept frame is still 224 bytes.
3. **Every 512 ticks a poll returns to the driver**, giving all kept frames back.
4. So between two polls at most 512 × (224 + 8) bytes, about **116 KiB**, stay on the native stack. An engine starts with at least 256 KiB left (`entry.rs` `execute_entry` takes a fresh 2 MiB segment otherwise) and refuses recoverably below 128 KiB (`depth_room`, `poll_resume`): the bound fits with about 12 KiB to spare, and were it ever exceeded the result would be a Lisp error, not a crash.

## Long workloads

| Workload | Baseline | Candidate |
| --- | --- | --- |
| `loops.py`: 22 operations (arithmetic, `cons`, `car`, `gethash`, `puthash`, `aref`, `funcall` of a lambda, a `defun` call, `concat`, `format`, `goto-char`, `let`, `setcar`, `condition-case`, `apply`, `accept-process-output`, …), each in a loop of 1,500,000 | 22 of 22 | 22 of 22 |
| `leaf.py`: 46 kinds of call (primitives, aliases, advised functions, `string-match`, buffer edits, …), 1,200 in one body | 46 of 46 | 46 of 46 |
| `C-g` in the editor's window during six long workloads (a tight loop, calls, allocation and collection, a native primitive, reentrant `eval`, deep forms) | 6 of 6 quit | 6 of 6 quit |

These are the release-only reproductions of the original Win64 defect; they fail by exhausting the stack when a hand-over leaks a frame per instruction.

## Status: partial, and what would close it

On Linux the bound is held by a test: upstream's [`threaded/dispatch_tests.rs`][dispatchtests] reads its own test binary's machine code with GNU `nm` and `objdump` in the optimized `gate` profile, and `every_dispatch_is_a_jump` passes on the staged tree, as do the constant-native-stack call tests (`register_tests`).

On Windows point 1 is the compiler's choice, read on these programs, not a guarantee of the language: **no test holds it on Windows**. If a later compiler turned a plain hand-over into a `call`, a long straight run of non-call forms could exhaust the stack before the next tick. The remedy is a Windows port of that test, reading PE with `dumpbin` and names with `dbghelp`, as the scripts used here do by hand, so that a build that breaks point 1 fails before it ships.

---

<small>See more: [Upstream `threaded/`](https://github.com/romacs-org/romacs/tree/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/threaded) `a1abcc8d` · [Upstream `dispatch_tests.rs`][dispatchtests] `a1abcc8d`</small>

[dispatchtests]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/threaded/dispatch_tests.rs
