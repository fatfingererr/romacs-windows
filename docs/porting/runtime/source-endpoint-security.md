# Source and Endpoint Security

Sources and endpoints are capabilities with identity and access rules, not unclassified path strings passed through the VM.

```mermaid
flowchart LR
    Input[Source or endpoint request] --> Resolve[Resolve native object]
    Resolve --> SID[Same-user SID]
    SID --> ACL[Explicit ACL]
    ACL --> Store[Protected file or endpoint]
    Store --> VM[VM capability boundary]
```

**Source capability** identifies an asynchronous producer and its owner. **Endpoint capability** identifies a local connection target with private discovery and bounded protocol behavior.

**Windows identity.** The user's SID and ACLs define access. POSIX mode bits or a synthetic UID are not used as substitutes.

**Secure storage.** State files and directories are created with explicit ownership and access rules. Reopen and unauthorized-principal cases belong to the same security contract as creation.

---

**Immutable source references:** [Shared architecture at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
