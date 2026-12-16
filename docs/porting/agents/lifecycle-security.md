# Agent Lifecycle and Security

Agent lifecycle and security are one contract: endpoint privacy, owner identity, bounded records, and epoch-safe cleanup depend on each other.

- Use one native process and completion registry.
- Declare editor-child or persistent ownership explicitly.
- Require same-user endpoint and route-file validation.
- Preserve bounded records and structured errors.
- Keep chat, approval, journal, replay, and delegation semantics observable.
- Define cleanup, reconnect, epoch, and stale-result behavior.
- Reject false success for stop, attach, replay, or process creation.
- Keep POSIX compatibility layers and unauthenticated alternate transports outside the design.

```mermaid
flowchart LR
    Identity[Owner identity] --> Endpoint[Private endpoint]
    Endpoint --> Protocol[Bounded protocol]
    Protocol --> Epoch[Connection epoch]
    Epoch --> Lifecycle[Stop, cleanup, and replay]
    Lifecycle --> Identity
```

**Baseline reference.** The immutable capability matrix separates the documented Windows implementation from additional design contracts in this chapter.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
