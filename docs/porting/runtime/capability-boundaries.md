# Runtime Capability Boundaries

VM evaluation, shared memory, worker startup, and live images are separate capability layers. Evidence for one does not establish the others.

```mermaid
flowchart TD
    VM[Native VM evaluation] --> Lisp[Core Lisp behavior]
    VM --> Host[Native host capabilities]
    Heap[Shared file-heap semantics] --> Isolate[Worker VM startup]
    Mapping[Fixed-address mapping semantics] --> Image[Live images]
    Lisp -. does not imply .-> Isolate
    Lisp -. does not imply .-> Image
```

**Shared file heap** requires mapping, ownership, frozen-input, and recovery behavior. **Live images** additionally require address and atomic-restore contracts.

**Source-loading path.** Startup that loads Lisp from source is a complete execution path in its own right; it is not evidence of snapshot restoration.

**Static baseline.** The capability matrix records which of these layers are present in the pinned Windows tree.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Shared architecture at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md).
