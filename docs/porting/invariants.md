# Windows Porting Invariants

Cross-cutting invariants prevent a local native shortcut from weakening the rest of the machine.

- The VM remains independent of renderer, font, video, and webview implementation.
- Lisp-visible effects are applied by their owner at a sequential boundary.
- Native handles have explicit ownership, inheritance, and cleanup rules.
- Private endpoints retain same-user access control and bounded protocols.
- Save operations preserve identity, ACLs, locks, backups, and failure behavior.
- Unsupported optional facilities report absence instead of simulating success.
- No second asynchronous runtime, process spawner, or agent backend is introduced.
- No unauthenticated TCP listener or named-pipe substitution replaces the private service contract.

```mermaid
flowchart TD
    Native[Native mechanism] --> Owner[Same owner]
    Native --> Security[Same security guarantee]
    Native --> Failure[Same failure semantics]
    Owner --> Contract[Romacs contract preserved]
    Security --> Contract
    Failure --> Contract
```

---

**Immutable source references:** [Shared architecture at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
