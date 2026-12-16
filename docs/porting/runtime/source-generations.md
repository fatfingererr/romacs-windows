# Source Generations

Generation-tagged source identity prevents a late completion from an earlier resource lifetime from resuming a newer operation.

```mermaid
sequenceDiagram
    participant S as Source registry
    participant A as Wait A
    participant B as Wait B
    S->>A: Issue key (source X, generation 1)
    A->>S: Close or replace source X
    S->>B: Issue key (source X, generation 2)
    A-->>S: Late completion for generation 1
    S-->>A: Reject as stale
    B-->>S: Completion for generation 2
    S-->>B: Deliver to matching wait
```

**Identity includes incarnation.** A reused numeric handle or pathname is insufficient.

**Lifecycle coverage.** Close, replacement, cancellation, and completion all consult the same registry. Stale events are discarded or reported according to the protocol rather than applied to the wrong owner.

**Runtime integration.** Native completion registration feeds the existing Romacs wait model; polling is not a substitute for source identity.

---

**Immutable source references:** [Shared architecture at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md).
