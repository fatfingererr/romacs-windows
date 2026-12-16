# Runtime and Lisp Machine

The runtime combines a native Rust machine with an Emacs Lisp environment. It is not an embedding of GNU Emacs inside a Rust shell: the evaluator, collector, reader, compiler, primitives, and editor state are implemented within the Romacs architecture, while GNU and Romacs Lisp provide behavior and policy.

## Responsibility split

### Rust

Rust provides object memory and garbage collection, Lisp reading and evaluation, compilation, loading, primitives, buffer and text operations, processes, timers, syntax infrastructure, and host integration. The main machine is represented by `romacs_vm::Vm` in `crates/romacs-vm`.

Performance-sensitive editor facilities are native: regular expressions, JSON, tree-sitter, syntax summaries, font and layout processing, and rendering support do not need to round-trip through Lisp for every low-level operation.

### Emacs Lisp

Lisp carries commands, modes, keymaps, user policy, startup behavior, UI composition, and integrations. GNU Lisp remains a compatibility source, while Romacs-specific Lisp extends the machine. A deliberate behavioral difference from GNU must be recorded in `ledger/divergences/` rather than hidden in an implementation detail.

The split is not “Rust for the application, Lisp for plugins.” Lisp is the editor's policy and extension environment, while Rust implements the machine on which that policy runs.

## Editor state boundaries

`romacs-store` owns versioned text and the associated markers, text properties, overlays, undo history, and transactions. It deliberately contains no evaluator. `romacs-core` contains turn, wait, and per-buffer claim types plus pure editor modules, also without an evaluator.

This separation gives the runtime three useful properties:

- text storage can be tested without running Lisp;
- mutation rules can be expressed independently of display code;
- snapshots and worker execution can consume stable state without sharing arbitrary VM memory.

A command edits a buffer while holding the appropriate write claim. Other work may continue when it does not require the same owned state.

## Turns, parking, and waits

Input is executed as a host-parked turn. During that turn, commands, ripe timers, and window-change hooks can run and modify editor state. When an operation waits for I/O, the turn parks off the native stack instead of occupying the host thread with a nested blocking loop.

The result is a cooperative execution model with explicit suspension points. It preserves sequential Lisp semantics while allowing the host to continue processing unrelated work. Parking is therefore an architectural mechanism, not merely an optimization.

## Startup and live images

Romacs supports world snapshots and atomic session images in its shared design. These carry initialized Lisp and session state across supervised restarts, reducing cold-start work and supporting a Smalltalk-style live image.

A live image is more than a serialized heap. Address mapping, object validity, external resources, atomic replacement, and recovery must all have explicit contracts. A platform that cannot yet provide those contracts must retain a correct source-loading path rather than claiming snapshot support.

## Worker VMs

`isolate-spawn` runs CPU-bound, pure Elisp work in pooled worker VMs over frozen snapshots. Workers exchange messages rather than sharing mutable Lisp objects. Suitable work includes parsing, searching, synchronization, and other background computation whose inputs can be frozen.

The snapshot and message boundary is essential. A worker result is applied by the owning VM only when it is still relevant to current editor state; worker execution never becomes hidden concurrent mutation of live Lisp objects.

## Compatibility and verification

GNU behavior is a compatibility reference, not an architectural template. The pinned GNU test suite is kept byte-identical except for declared exclusions, and Romacs adds its own ERT, primitive, integration, and GUI checks.

Runtime changes should therefore answer three questions:

1. Does the change preserve Lisp's sequential semantics?
2. Does it keep storage, evaluation, and presentation dependencies in their assigned layers?
3. Is every intentional divergence from GNU explicit and tested?

## Sources

- [Romacs runtime map and invariants](https://github.com/romacs-org/romacs/blob/master/ARCHITECTURE.md)
