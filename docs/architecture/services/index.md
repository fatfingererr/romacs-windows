# Process and Service Boundaries

The core machine remains self-contained. Foreign runtimes and independent state integrate through explicit C ABI or process boundaries rather than becoming hidden build dependencies.

```mermaid
flowchart TD
    Work[Capability] --> Hot{Hot path or direct VM state?}
    Hot -->|Yes| Rust[In-process Rust]
    Hot -->|No| Policy{User policy or composition?}
    Policy -->|Yes| Lisp[Emacs Lisp]
    Policy -->|No| Pure{Short, pure, stable C ABI?}
    Pure -->|Yes| FFI[libffi]
    Pure -->|No| Service[External service]
```

**Reading path.**

1. [Boundary Selection](/architecture/services/boundary-selection)
2. [Service Contract](/architecture/services/service-contract)
3. [Service Examples](/architecture/services/examples)
4. [Transport and Lifecycle](/architecture/services/transport-lifecycle)

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
