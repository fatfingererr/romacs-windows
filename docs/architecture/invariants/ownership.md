# Ownership Invariants

Every mutable resource has an owner, and every cross-boundary effect has a defined application point.

- Lisp-visible mutation occurs on the state owner at a sequential boundary.
- Buffer mutation requires the corresponding write claim.
- Rendering consumes immutable snapshots and does not mutate editor state.
- Worker VMs receive frozen inputs and return messages.
- External services own their runtime and never access VM memory or Lisp objects.
- Asynchronous requests define cancellation, timeout, stale-result, and failure behavior.

```mermaid
flowchart LR
    Mutation[Requested effect] --> Owner{Correct owner?}
    Owner -->|No| Reject[Reject or route]
    Owner -->|Yes| Claim[Acquire required claim or identity]
    Claim --> Boundary[Apply at clean boundary]
    Boundary --> Publish[Publish immutable result]
```

**No hidden owner.** A renderer, worker, or service does not become an editor-state owner merely because direct access would be convenient.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
