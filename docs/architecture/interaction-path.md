# Primary Interaction Path

A single input crosses three ownership domains: the host schedules work, the VM changes editor state, and the display consumes an immutable result.

```mermaid
sequenceDiagram
    participant H as Application host
    participant V as Main VM
    participant S as Editor store
    participant L as Layout
    participant R as Render thread
    H->>V: Start a host-parked turn
    V->>V: Run commands, timers, and hooks
    V->>S: Edit under a buffer write claim
    V-->>H: Park at an asynchronous wait, or finish
    V->>L: Publish immutable frame input
    L->>R: Scene and drawing data
    R->>H: Present the GPU surface
```

**State changes stop at the snapshot.** Layout and rendering cannot call back into buffer mutation. A slow paint therefore delays presentation rather than rewriting editor history.

**Waits are explicit.** An unfinished I/O operation suspends the turn off the native stack. The host can schedule unrelated work without nesting a second event loop inside the command.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
