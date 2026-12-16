# Service Invariants

A service remains outside the core machine even when it is tightly integrated at the Lisp UI boundary.

**Optional and bounded.** The core builds and boots without the service. Protocol frames have limits, waits have deadlines, and failures are data.

**Supervised.** Service ownership is user-managed, editor-child, keeper-owned, or one-shot. No hidden second supervisor appears.

**Independent.** Packaging does not add a foreign runtime requirement to Romacs. The service owns its runtime and state.

**Epoch-safe.** A restart creates a new epoch, invalidates old handles, and requires reconciliation.

```mermaid
flowchart TD
    Failure[Service failure or disconnect] --> Event[Structured error or death event]
    Event --> Lisp[Lisp owner receives event]
    Lisp --> User[Actionable user-visible result]
    Lisp --> Restart[Explicit restart decision]
    Restart --> Epoch[New epoch and fresh handles]
```

---

**Immutable source references:** [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
