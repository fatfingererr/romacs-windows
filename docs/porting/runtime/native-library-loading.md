# Native Library Loading

Native library resolution is constrained so foreign calls do not depend on uncontrolled DLL search locations.

**Resolution rules.**

- Identify the intended library and its native dependency contract.
- Avoid implicit resolution through `PATH` or the process working directory.
- Load through the constrained Windows library mechanism.
- Report missing or incompatible libraries as explicit errors.

```mermaid
flowchart LR
    Name[Requested library] --> Resolve[Constrained resolution]
    Resolve --> Validate[Architecture and dependency validation]
    Validate --> Load[Native DLL handle]
    Load --> FFI[libffi call boundary]
    FFI --> VM[Synchronous VM execution]
```

**FFI boundary.** A foreign call runs on the calling VM. A crash can terminate the process and a slow call can stall it; stateful or long-running work belongs in an external service.

**Evidence distinction.** Constrained loading and the presence of `libffi` do not by themselves prove the complete Lisp foreign-call suite.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
