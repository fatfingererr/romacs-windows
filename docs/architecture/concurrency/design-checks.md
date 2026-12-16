# Concurrency Design Checks

A concurrent design is reviewable only when its ownership, identity, and failure behavior are written down.

1. Name the owner of every mutable input and output.
2. Define the snapshot, message, or protocol crossing each boundary.
3. Specify cancellation, timeout, quit, and stale-result behavior.
4. Set queue limits and the backpressure policy.
5. Define thread or process failure propagation.
6. Separate a shared contract from the native mechanism that implements it.
7. Test both successful completion and rejection of late or invalid work.

```mermaid
flowchart LR
    Owner[Owner] --> Protocol[Bounded protocol]
    Protocol --> Identity[Request and source identity]
    Identity --> Limits[Timeout and queue limits]
    Limits --> Failure[Failure and cancellation]
    Failure --> Apply[Sequential owner decision]
```

A missing answer is a design gap, not an implementation detail to be discovered under load.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
