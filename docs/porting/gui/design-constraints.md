# GUI Design Constraints

The graphical host is constrained by the same architecture as every other Romacs host.

- No terminal frontend substitutes for the graphical Lisp machine.
- No Windows-only editor core bypasses shared commands and buffer claims.
- No renderer reads or mutates live Lisp objects.
- No synthetic input shortcut avoids normal command dispatch.
- IME composition and CJK fallback are part of text correctness.
- ACLs, locks, backups, and streams are part of save correctness.
- GPU and native-window errors remain outside evaluator state.

```mermaid
flowchart LR
    NativeEvent[Native event] --> SharedCommand[Shared command]
    SharedCommand --> Claim[Write claim if needed]
    Claim --> State[Editor state]
    State --> Snapshot[Immutable snapshot]
    Snapshot --> NativeSurface[Native surface]
```

This loop is the only editor path; native convenience APIs do not create shortcuts around it.

---

**Immutable source references:** [Shared architecture at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md); [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
