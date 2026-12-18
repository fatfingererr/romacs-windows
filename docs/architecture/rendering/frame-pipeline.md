# Frame Pipeline

The immutable snapshot is the synchronization point between editor execution and presentation. Render work never traverses live Lisp objects.

<ArchifyDiagram name="frame-pipeline" />

**VM responsibility** ends with well-formed display data. **Layout responsibility** is a pure transformation into positioned content. **Display-runtime responsibility** is thread and surface ownership. **Renderer responsibility** is GPU drawing.

This pipeline permits stale or superseded frames to be dropped without affecting editor correctness.

---

<small>See more: [Romacs architecture](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
