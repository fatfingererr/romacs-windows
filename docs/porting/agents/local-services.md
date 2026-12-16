# Local Service Integration

Local agent services extend the completion and process runtime with private sockets, route files, bounded records, and reconnect semantics.

```mermaid
flowchart LR
    Editor[Romacs client] --> Route[Verified route file]
    Route --> Socket[Private local socket]
    Socket --> Registry[Shared completion registry]
    Registry --> Host[Agent host or relay]
    Host --> Epoch[Connection epoch]
    Epoch --> Editor
```

**Integration requirements.** Same-user endpoint discovery, ACL validation, protocol limits, cancellation, disconnect events, cleanup, and a new epoch after restart.

**Contract boundary.** A route file or socket implementation alone does not provide persistent ownership, replay, or delegation. Those capabilities compose separate contracts.

**Baseline distinction.** The pinned Windows README documents the editor-child stdio shape; the local-service design is not an implementation claim beyond that baseline.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
