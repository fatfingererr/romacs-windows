# Worker VMs

Worker VMs run pure, CPU-bound Elisp over frozen inputs. They exchange messages with the owning VM instead of sharing mutable Lisp objects.

```mermaid
sequenceDiagram
    participant M as Main VM
    participant F as Frozen snapshot
    participant W as Worker VM
    M->>F: Freeze inputs and version
    F->>W: Start pure computation
    W->>W: Parse, search, or transform
    W-->>M: Message with result and version
    M->>M: Reject stale result or apply at owner boundary
```

**Suitable work** includes parsing, searching, synchronization, and transformations whose inputs can be frozen and whose outputs are data.

**Unsuitable work** includes arbitrary mutation of live buffers or direct access to host resources. Those operations belong to the owning VM or an external service.

**Freshness rule.** The result is associated with the input version. Newer edits make an old result stale rather than allowing background computation to overwrite them.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
