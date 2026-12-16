# Worker Isolation

Isolation converts background computation into an explicit request and response over frozen data.

**Input contract:** a frozen snapshot, a version or identity, and a pure computation.

**Output contract:** a message containing the result and the identity from which it was derived.

```mermaid
flowchart LR
    Request[Versioned frozen request] --> Worker[Worker VM]
    Worker --> Result[Versioned result]
    Result --> Check{Still matches owner state?}
    Check -->|Yes| Apply[Apply at sequential boundary]
    Check -->|No| Discard[Discard as stale]
```

**No hidden writes.** The worker cannot mutate live buffers or arbitrary Lisp objects. The main owner decides whether and how to apply a result.

This model makes cancellation and stale-result behavior visible instead of relying on timing to protect correctness.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
