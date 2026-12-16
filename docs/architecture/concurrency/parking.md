# Parking Instead of Nested Blocking

Parking removes a suspended computation from the native stack. The host can schedule another turn without entering a recursive event loop.

```mermaid
sequenceDiagram
    participant H as Host scheduler
    participant V as Main VM
    participant I as I/O source
    H->>V: Run turn A
    V->>I: Start asynchronous operation
    V-->>H: Park turn A
    H->>V: Run unrelated turn B
    I-->>H: Completion for A
    H->>V: Resume A if identity is valid
```

**A complete parking contract includes:** source identity, completion identity, cancellation, timeout, quit behavior, and a defined owner for visible effects.

**Stale completions are not applied.** Restart, source replacement, or ownership change invalidates the identity associated with an earlier wait.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
