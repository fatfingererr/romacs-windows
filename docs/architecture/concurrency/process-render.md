# Process and Render Execution

Processes and render threads execute outside the main VM for different reasons, but both communicate through owned data rather than shared mutation.

| Boundary | Data crossing it | Backpressure and failure |
| --- | --- | --- |
| Native process | Bytes, exit status, filter and sentinel events | Cancellation, bounded waits, explicit child lifetime |
| Render thread | Immutable snapshots and scene data | Coalescing, frame dropping, surface recovery |

**Process events** resume or notify the VM, which applies Lisp-visible effects. A child process never edits a buffer directly.

**Render work** consumes the newest valid snapshot. The render thread cannot call back into Lisp to repair or request editor mutation.

**Shared rule.** Independent execution has a bounded protocol and a failure event; it never becomes an unbounded queue or an invisible owner of editor state.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
