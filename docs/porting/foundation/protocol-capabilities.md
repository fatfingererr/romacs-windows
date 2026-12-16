# Protocol Capability Boundaries

Portable record types can be shared even when a particular transport or supervisor is outside a platform's implementation.

**Portable layer.** `romacs-record` framing, version ranges, request identities, payload limits, and data models remain platform-independent.

**Native layer.** Socket creation, handle or descriptor transfer, supervision, and endpoint discovery require native implementations of the same contract.

```mermaid
flowchart LR
    Types[Portable records and requests] --> Contract[Service contract]
    Contract --> Transport[Native transport capability]
    Contract --> Supervisor[Native supervision capability]
    Transport --> Discovery[Runtime discovery]
    Supervisor --> Discovery
```

**Honest absence.** Keeper and remote data types do not imply an active keeper or remote connection. Optional capabilities are discovered at runtime, and the core editor boots without them.

**No fabrication.** A missing descriptor, connection, or owner is never replaced with a fabricated success value.

---

**Immutable source references:** [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md); [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
