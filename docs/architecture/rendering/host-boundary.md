# Display Host Boundary

The application host translates native events and surfaces into shared contracts. Platform details terminate at this edge instead of forming a second editor model.

```mermaid
flowchart LR
    Events[Native window and input events] --> Translate[Host translation]
    Translate --> Commands[Shared VM command path]
    Surface[Native window surface] --> Runtime[Display runtime]
    Runtime --> Snapshot[Shared frame contract]
    Snapshot --> Surface
```

**Input side.** Keyboard, composition, clipboard, and pointer events become ordinary VM commands or editor operations.

**Output side.** The host owns the native surface and connects it to the display runtime. Fonts, GPU selection, and window behavior stay outside the evaluator.

**Portability rule.** A native mechanism may change event representation or surface ownership, but not buffer claims, Lisp-visible commands, or snapshot immutability.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
