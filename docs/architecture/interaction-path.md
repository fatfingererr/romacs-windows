# Primary Interaction Path

A single input crosses three ownership domains: the host schedules work, the VM changes editor state, and the display consumes the result.

<ArchifyDiagram name="interaction-path" />

**Think of the immutable snapshot as a photograph of the editor at one instant.** The buffer can keep changing afterward, but that photograph does not change. Layout and rendering read the same stable version, so they need neither Lisp callbacks nor protection against text changing halfway through a paint. The trade-off is that snapshots must be prepared and transferred, and an obsolete frame should be discarded rather than patched.

**State changes stop at the snapshot.** Layout and rendering cannot call back into buffer mutation. A slow paint therefore delays presentation rather than rewriting editor history.

**Waits are explicit.** An unfinished I/O operation suspends the turn off the native stack. The host can schedule unrelated work without nesting a second event loop inside the command.

---

<small>See more: [Romacs architecture](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
