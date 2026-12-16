# Foundation

The foundation establishes path correctness, reproducible native inputs, memory policy, and protocol boundaries before higher-level capabilities depend on them.

```mermaid
flowchart LR
    Paths[Canonical paths] --> Build[Native build environment]
    Integrity[Source integrity] --> Build
    Build --> Compile[Compilation boundaries]
    Compile --> Memory[Allocator and memory policy]
    Memory --> Protocol[Protocol capabilities]
```

**Reading path.**

1. [Canonical Paths](/porting/foundation/canonical-paths)
2. [Native Build Environment](/porting/foundation/build-environment)
3. [Source Integrity](/porting/foundation/source-integrity)
4. [Native Compilation Boundaries](/porting/foundation/native-compilation)
5. [Allocator and Memory Policy](/porting/foundation/allocator-memory)
6. [Protocol Capability Boundaries](/porting/foundation/protocol-capabilities)
7. [Porting Invariants](/porting/invariants)

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
