# Editor State

Editor state is deliberately separable from evaluation. `romacs-store` owns versioned text and related metadata, while `romacs-core` owns turn, wait, claim, and pure editor types.

| State | Owner | Evaluator dependency |
| --- | --- | --- |
| Versioned text and transactions | `romacs-store` | None |
| Markers, properties, overlays, undo | `romacs-store` | None |
| Turns, waits, buffer claims | `romacs-core` | None |
| Lisp-visible buffers and commands | `romacs-vm` | Yes |

**Why separation matters.**

- Storage behavior can be tested without running Lisp.
- Mutation rules remain independent of fonts and rendering.
- Frozen inputs can cross snapshot and worker boundaries without sharing arbitrary VM objects.

```mermaid
flowchart LR
    Command[Lisp command] --> Claim[Buffer write claim]
    Claim --> Transaction[Store transaction]
    Transaction --> Version[New editor version]
    Version --> Snapshot[Owned display or worker input]
```

A command changes text through the claim and transaction path; presentation observes the resulting version rather than the command's temporary working state.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
