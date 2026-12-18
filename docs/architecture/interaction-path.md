# Primary Interaction Path

A single input crosses three ownership domains: the host schedules work, the VM changes editor state, and the display consumes an immutable result.

<ArchifyDiagram name="interaction-path" />

**State changes stop at the snapshot.** Layout and rendering cannot call back into buffer mutation. A slow paint therefore delays presentation rather than rewriting editor history.

**Waits are explicit.** An unfinished I/O operation suspends the turn off the native stack. The host can schedule unrelated work without nesting a second event loop inside the command.

---

<small>See more: [Romacs architecture](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
