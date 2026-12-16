# Frame Pipeline

The immutable snapshot is the synchronization point between editor execution and presentation. Render work never traverses live Lisp objects.

```mermaid
sequenceDiagram
    participant V as Main VM
    participant P as Display protocol
    participant L as Layout
    participant D as Display runtime
    participant G as GPU renderer
    V->>P: Publish immutable frame at turn boundary
    P->>L: Owned layout input
    L->>D: Positioned scene and drawing data
    D->>G: Submit on render thread
    G-->>D: Presented surface
    Note over V,G: No render-stage buffer mutation
```

**VM responsibility** ends with well-formed display data. **Layout responsibility** is a pure transformation into positioned content. **Display-runtime responsibility** is thread and surface ownership. **Renderer responsibility** is GPU drawing.

This pipeline permits stale or superseded frames to be dropped without affecting editor correctness.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
