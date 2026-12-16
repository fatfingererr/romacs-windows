# System Layers

Each layer owns a different kind of decision. Dependencies point toward narrow contracts instead of allowing the application host to become a universal integration point.

| Layer | Owns | Does not own |
| --- | --- | --- |
| Application host | Native events, startup, batch execution, timers, paint scheduling | Lisp evaluation or editor policy |
| Lisp machine | Objects, GC, reader, evaluator, compiler, primitives, command loop | GPU or window-system implementation |
| Editor state | Text, markers, properties, overlays, undo, transactions, claims | Evaluation or presentation |
| Display contract | Immutable frame data and owned layout input | Rendering policy |
| Presentation | Faces, fonts, layout, scenes, GPU drawing | Lisp-visible mutation |
| Lisp | Commands, modes, keymaps, UI composition, user policy | Native object-memory implementation |
| Services | Foreign runtimes and independent lifetimes | Direct access to VM memory |

```mermaid
flowchart BT
    Contracts[Pure data and protocol crates] --> VM[VM]
    Contracts --> Store[Editor state]
    Contracts --> Display[Presentation]
    Lisp[Lisp policy] --> VM
    VM --> Host[Host traits]
    Display --> Host
```

**Key rule.** Pure components can be tested without constructing a VM, and the VM can be tested without constructing a renderer.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
