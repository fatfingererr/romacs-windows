# Architecture Overview

Romacs is a Lisp machine implemented in Rust, with Emacs Lisp as its runtime language. It is a GPU-backed graphical application and a batch executor, not a terminal frontend or an embedding of GNU Emacs inside another shell.

This section describes the shared Romacs architecture. Platform implementation choices and their verification status belong to [Porting](/porting/).

## System layers

| Layer | Responsibility | Primary locations |
| --- | --- | --- |
| Application host | Window events, startup, batch execution, timers, and the paint loop | `crates/romacs-vm-gui` |
| Lisp machine | Object memory, collection, reader, evaluator, compiler, primitives, and command loop | `crates/romacs-vm` |
| Editor state | Versioned buffers, text, markers, properties, overlays, undo, transactions, turns, waits, and claims | `crates/romacs-store`, `crates/romacs-core` |
| Display contract | Immutable data exchanged between the VM and display subsystems | `crates/romacs-display-protocol`, `crates/romacs-layout-input` |
| Presentation | Layout, faces, fonts, scene construction, and GPU rendering | `crates/romacs-layout`, `crates/romacs-face`, `crates/romacs-font`, `crates/romacs-display-runtime`, `crates/romacs-renderer-wgpu` |
| Extensions and policy | Commands, modes, UI composition, service orchestration, and user customization | `lisp/` |
| External capabilities | Optional agents, browser, keeper, and foreign ecosystem services | Separate processes under the service contract |

The central dependency rule is that the VM does not depend on a renderer, layout engine, font stack, video implementation, or webview. Display data crosses explicit contracts, and pure editor or presentation components remain testable without a VM.

## The primary interaction path

```text
Host input event
        |
        v
romacs-vm-gui
        |
        v
Host-parked turn on the main VM
        |
        +--> Commands, timers, and hooks
        +--> Buffer edits under write claims
        +--> Asynchronous waits park off the native stack
        |
        v
Immutable frame snapshot
        |
        v
romacs-layout -> romacs-display-runtime -> romacs-renderer-wgpu
```

This path separates three kinds of change: editor state changes on the VM side, presentation snapshots cross the display boundary, and pixels are produced by the render thread. A slow paint must not become an editor-state mutation, and a renderer failure must not corrupt Lisp objects.

## Design principles

1. **Rust owns the machine.** Hot paths, memory management, parsing infrastructure, local protocols, and process supervision belong in Rust.
2. **Emacs Lisp owns policy.** Commands, modes, UI behavior, and composition remain programmable without changing the native machine.
3. **Ownership is explicit.** Buffer claims, immutable snapshots, message passing, and service-owned state replace ambiguous shared mutation.
4. **Waiting is not blocking.** A parked VM turn or an asynchronous service request must not stall unrelated editor work.
5. **Foreign runtimes stay outside.** Optional ecosystems integrate through bounded protocols rather than being loaded into the VM process.
6. **Compatibility is observable.** GNU-visible behavior is tested at Lisp and command boundaries; internal implementation need not imitate GNU Emacs.

## Reading the design documents

- [Runtime and Lisp Machine](/architecture/runtime) covers evaluation, editor state, parking, snapshots, and worker VMs.
- [Display and Rendering](/architecture/rendering) covers the immutable frame pipeline and presentation ownership.
- [Concurrency and Responsiveness](/architecture/concurrency) explains how sequential Lisp semantics coexist with parallel work.
- [Process and Service Boundaries](/architecture/services) defines when a capability belongs in Rust, Lisp, a C call, or another process.
- [Architectural Invariants](/architecture/invariants) lists the rules that local changes must preserve.
- [Repository Map](/architecture/repository-map) locates the components named by these documents.

These pages describe design contracts, not a platform support matrix. No pending feature should be read as a release promise.

## Sources

- [Upstream Romacs architecture](https://github.com/romacs-org/romacs/blob/master/ARCHITECTURE.md)
