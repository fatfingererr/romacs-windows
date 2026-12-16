# Turns and Waits

Host-parked turns preserve sequential Lisp semantics without making an I/O wait occupy the native stack or block unrelated editor activity.

```mermaid
stateDiagram-v2
    [*] --> Ready
    Ready --> Running: Host schedules a turn
    Running --> Parked: Operation awaits I/O
    Parked --> Ready: Completion, cancellation, or timeout
    Running --> Publishing: Turn completes
    Publishing --> Ready: Immutable frame published
```

**A running turn** executes commands, ripe timers, and window-change hooks. Visible mutation occurs on the state owner at a defined boundary.

**A parked turn** retains a resumable computation without a recursive host event loop. Completion carries enough identity to reject stale results after ownership changes.

**Required behavior.** Cancellation and quit reach the wait, queues remain bounded, and the owner applies results only when they still describe the relevant editor state.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md); [Host parking at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm/src/park.rs).
