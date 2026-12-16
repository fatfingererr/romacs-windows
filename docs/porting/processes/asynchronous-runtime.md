# Asynchronous Process Runtime

Native process execution extends the existing Romacs runtime rather than adding a Windows-specific spawner or event loop.

**Shared Lisp surface.** Process creation, channels, filters, sentinels, exit status, cancellation, and standard-I/O behavior retain their existing semantics.

**Native mechanism.** Windows handles and I/O completion ports provide asynchronous completion. The registry translates them into Romacs source and wait events.

```mermaid
flowchart LR
    Request[Lisp process request] --> Shared[Shared process model]
    Shared --> Native[Native process adapter]
    Native --> IOCP[Completion registry]
    IOCP --> Shared
    Shared --> Owner[Owning VM applies effects]
```

**Exclusions.** POSIX `fork` or signal emulation, busy polling, nested blocking loops, and a second asynchronous runtime are not part of the design.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Shared architecture at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md).
