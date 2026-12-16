# Bounded Stack Growth

Reader and compiler recursion use an explicit stack-growth mechanism with limits and failure behavior under the Windows native stack budget.

```mermaid
flowchart TD
    Enter[Nested reader or compiler call] --> Check{Remaining stack budget sufficient?}
    Check -->|Yes| Continue[Continue on native stack]
    Check -->|No| Grow[Grow within configured bound]
    Grow --> Continue
    Grow --> Limit{Bound exceeded?}
    Limit -->|Yes| Error[Defined error, not memory corruption]
    Continue --> Return[Unwind and restore execution state]
```

**Not a fixed-size workaround.** Merely selecting a larger initial stack does not define behavior for arbitrary nesting.

**Not unbounded growth.** A resource limit and a Lisp-visible failure path are part of the contract.

**Verification shape.** Deeply nested valid input, invalid input, limit exhaustion, and cleanup exercise both growth and return paths.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
