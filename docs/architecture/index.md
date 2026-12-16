# Romacs Architecture

Romacs is a graphical Lisp machine written in Rust and programmed in Emacs Lisp. This guide moves from the whole system to the contracts that keep each subsystem independent.

```mermaid
flowchart LR
    Input[Host input] --> Host[Application host]
    Host --> VM[Main Lisp VM]
    Lisp[GNU and Romacs Lisp] <--> VM
    VM <--> Store[Versioned editor state]
    VM --> Snapshot[Immutable frame snapshot]
    Snapshot --> Layout[Pure layout]
    Layout --> Render[Render thread and GPU]
    VM <--> Services[Optional external services]
```

**Learning order.**

1. [System Layers](/architecture/system-layers) names the components and their responsibilities.
2. [Primary Interaction Path](/architecture/interaction-path) follows one input through editing and painting.
3. [Design Principles](/architecture/design-principles) explains the rules behind the component choices.
4. [Reading Guide](/architecture/reading-guide) maps the detailed chapters.

**Detailed chapters.**

- [Runtime and Lisp Machine](/architecture/runtime/) — evaluation, language, state, waits, images, and isolates.
- [Display and Rendering](/architecture/rendering/) — snapshots, layout, hosts, external surfaces, and backpressure.
- [Concurrency and Responsiveness](/architecture/concurrency/) — ownership across sequential and parallel execution.
- [Process and Service Boundaries](/architecture/services/) — Rust, Lisp, C ABI, and external-process choices.
- [Architectural Invariants](/architecture/invariants/) — enforceable rules for dependencies and behavior.
- [Repository Map](/architecture/repository-map/) — source locations for every major contract.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
