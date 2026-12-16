# Private Local Transport

Windows `AF_UNIX` through WinSock is the native transport candidate that preserves the existing private stream-socket model and integrates with the shared completion registry.

**Transport requirements:**

- same-user endpoint and route-file validation;
- nonblocking registration with the shared completion registry;
- bounded NDJSON or record framing;
- cancellation, EOF, disconnect, and cleanup behavior;
- reconnect with a fresh service epoch.

```mermaid
flowchart LR
    Client[Romacs client] --> AFUNIX[WinSock AF_UNIX]
    AFUNIX --> IOCP[Shared completion registry]
    IOCP --> Service[Local agent service]
    Service --> AFUNIX
```

**Rejected substitutions.** An unauthenticated TCP listener or named-pipe redesign does not preserve the socket contract by assertion. Transport equivalence must be demonstrated through privacy, framing, lifecycle, and failure behavior.

---

**Immutable source references:** [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
