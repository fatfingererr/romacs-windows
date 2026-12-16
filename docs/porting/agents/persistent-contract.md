# Persistent Agent Contract

A persistent agent has an owner independent of one editor process. Persistence is a lifetime contract, not merely a process that has not exited.

```mermaid
flowchart TD
    Agent[Persistent agent host] --> Owner[Explicit persistent owner]
    Agent --> Lock[Ownership and liveness record]
    Agent --> Endpoint[Private control endpoint]
    Agent --> Journal[Durable journal]
    EditorA[Editor attachment A] --> Endpoint
    EditorB[Editor attachment B] --> Endpoint
    Endpoint --> Epoch[Host and attachment epochs]
```

**Required capabilities.** Hidden console operation, ownership validation, liveness, independent stop, bounded endpoint paths, replay, reattachment, and stale-handle rejection.

**Implementation distinction.** The pinned Windows baseline documents editor-child stdio. This page specifies the additional contract required for a persistent shape; it does not relabel that baseline as persistent.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
