# Process Capability Boundary

The process runtime is a foundation for agents and local services, but its presence does not imply every higher-level transport or lifetime model.

```mermaid
flowchart TD
    Process[Native process runtime] --> Stdio[Editor-child stdio host]
    Process --> Registry[Shared completion registry]
    Registry --> Socket[Native local-socket capability]
    Socket --> Relay[Relay and delegation contracts]
    Process -. does not imply .-> Keeper[Persistent ownership]
```

**Independent contracts.** Local socket access, route files, service epochs, keeper ownership, and persistent agent reattachment each require their own native behavior.

**Static baseline.** The pinned capability matrix identifies the process and agent shapes exposed by the source tree rather than inferring them from lower-level building blocks.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
