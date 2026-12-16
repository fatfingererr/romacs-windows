# Rust Machine

The `romacs_vm::Vm` type represents one Lisp machine. Rust implements the facilities whose correctness depends on native ownership, memory layout, or predictable low-level behavior.

```mermaid
flowchart TD
    Vm[romacs_vm::Vm] --> Objects[Object memory and GC]
    Vm --> Read[Reader]
    Vm --> Eval[Evaluator and compiler]
    Vm --> Prim[Primitives]
    Vm --> Buffers[Buffers and text]
    Vm --> Proc[Processes and timers]
    Vm --> Syntax[Syntax infrastructure]
```

**Native facilities include:** reading and evaluation, loading, object rooting, regular expressions, JSON, tree-sitter, syntax summaries, process supervision, and display-host integration.

**Boundary rule.** Native acceleration does not require every low-level operation to cross Lisp. Conversely, native code does not hide user policy in fixed application behavior; commands and modes remain Lisp programs.

**Source anchor.** The runtime map identifies `crates/romacs-vm` as the owner and separates pure components such as `romacs-store` and `romacs-core` from evaluation.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md); [romacs-vm at d82d94c3](https://github.com/romacs-org/romacs/tree/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm).
