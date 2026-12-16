# Emacs Lisp

Emacs Lisp is the runtime language for commands, modes, policy, and extensibility. GNU Lisp supplies a compatibility corpus; Romacs Lisp adds machine-specific capabilities.

**Lisp owns:**

- command definitions and the keymaps that invoke them;
- major and minor modes;
- startup composition and user options;
- UI behavior and service orchestration;
- integrations that should remain modifiable at runtime.

```mermaid
flowchart LR
    GNU[GNU Lisp compatibility source] --> Loadup[Loadup]
    Romacs[Romacs-specific Lisp] --> Loadup
    Init[User initialization] --> Loadup
    Loadup --> Commands[Commands and modes]
    Commands --> Primitives[Native VM primitives]
```

**Compatibility rule.** GNU is a source of expected behavior, not a template for internal architecture. An intentional behavioral difference receives a named record in `ledger/divergences/` and a compatibility test at the observable boundary.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md); [Lisp tree at d82d94c3](https://github.com/romacs-org/romacs/tree/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/lisp).
