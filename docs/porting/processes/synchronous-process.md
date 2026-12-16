# Synchronous Process Calls

Synchronous APIs such as `call-process` are implemented over the same native process semantics and cleanup rules as asynchronous execution.

```mermaid
sequenceDiagram
    participant L as Lisp call-process
    participant P as Process runtime
    participant C as Native child
    L->>P: Program, arguments, input, and destinations
    P->>C: Create and run native process
    C-->>P: Captured output and exit status
    P->>P: Drain output and close handles
    P-->>L: Documented status and destination effects
```

**No second backend.** Synchronous waiting does not justify different lookup, inheritance, output, or error semantics.

**Completion rule.** The API returns only after the required process and output semantics complete. Failure to start and nonzero exit remain distinguishable from success.

**Resource rule.** All native handles and child registrations have cleanup paths for normal return and errors.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
