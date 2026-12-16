# Runtime and Lisp Machine

The runtime is a real Emacs Lisp machine, not a scripting interface attached to a conventional editor. Its pages move from language responsibilities to state ownership and execution.

```mermaid
flowchart LR
    Lisp[Emacs Lisp policy] --> Reader[Reader and compiler]
    Reader --> Eval[Evaluator and primitives]
    Eval --> GC[Object memory and GC]
    Eval <--> Store[Editor store and core]
    Eval --> Wait[Turns and waits]
    Store --> Image[Snapshots and worker VMs]
```

**Reading path.**

1. [Responsibility Split](/architecture/runtime/responsibility-split)
2. [Rust Machine](/architecture/runtime/rust-machine)
3. [Emacs Lisp](/architecture/runtime/emacs-lisp)
4. [Editor State](/architecture/runtime/editor-state)
5. [Turns and Waits](/architecture/runtime/turns-and-waits)
6. [Live Images](/architecture/runtime/live-images)
7. [Worker VMs](/architecture/runtime/worker-vms)
8. [Compatibility and Verification](/architecture/runtime/compatibility)

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
