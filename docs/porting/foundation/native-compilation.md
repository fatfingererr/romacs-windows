# Native Compilation Boundaries

Native compilation adapts source constructs and ownership types without replacing the subsystem they implement.

**Tree-sitter interface.** MSVC does not support the C `[static N]` parameter syntax used in the affected interface. Removing that unsupported annotation preserves the parser API and linked-grammar design.

**Descriptor ownership.** `OwnedFd` remains Unix-only. A Windows handle is not declared interchangeable with a Unix descriptor; ownership and transfer use the appropriate native type.

**Wait abstraction.** Temporary wait types do not define a second runtime. The process architecture converges on the shared source, channel, filter, and sentinel contracts.

```mermaid
flowchart TD
    Source[Shared subsystem source] --> Syntax[Portable compiler syntax]
    Source --> Ownership[Native ownership types]
    Syntax --> Link[Native link]
    Ownership --> Link
    Link --> Same[Same Romacs behavioral contract]
```

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Shared architecture at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md).
