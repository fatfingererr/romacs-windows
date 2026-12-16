# Buffer Write Claims

A per-buffer write claim serializes mutation of one buffer without turning the entire editor into a single locked resource.

```mermaid
flowchart LR
    A[Command A] --> CA[Claim buffer A]
    B[Command B] --> CB[Claim buffer B]
    CA --> TA[Transaction A]
    CB --> TB[Transaction B]
    TA --> SA[Snapshot version A]
    TB --> SB[Snapshot version B]
```

**Claim scope is narrow.** A command holds the claim required for its mutation and releases it at a defined boundary. A claim is not held across an unbounded wait.

**Multi-resource transactions need order.** Acquisition order, completion order, and snapshot visibility prevent lock-order cycles and partially applied state.

**Independent buffers remain independent.** Work on buffer B does not require exclusion merely because buffer A is being edited.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md); [Buffer claims at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-core/src/claims.rs).
