# Allocator and Memory Policy

Allocator choice and shared-memory capabilities are explicit architectural properties rather than invisible build substitutions.

**Allocator contract.** The Windows build retains jemalloc through the patched crate and the required retain behavior. A system allocator is not silently substituted.

**Shared file heap.** Worker startup based on a shared file heap requires mapping, address, ownership, and recovery semantics. Those semantics form a separate capability contract; allocator presence does not prove them.

```mermaid
flowchart TD
    Allocator[jemalloc policy] --> Objects[VM object allocation]
    FileHeap[Shared file-heap contract] --> Workers[Worker VM startup]
    FileHeap --> Images[Image mapping requirements]
    Objects -. independent concern .-> FileHeap
```

**Design constraint.** Fixed-address and shared-mapping behavior must be implemented and tested as such. Conditional compilation or a different allocator cannot stand in for either capability.

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [Shared architecture](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
