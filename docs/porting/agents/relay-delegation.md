# MCP Relay and Delegation

MCP relay and delegation compose local connections with explicit worktree, session, and epoch ownership.

```mermaid
sequenceDiagram
    participant H as Agent harness
    participant R as MCP relay
    participant M as Romacs machine
    participant D as Delegated worktree session
    H->>R: Bounded MCP request
    R->>M: Tool or editor request
    M-->>R: Structured result or error
    R-->>H: MCP response
    H->>R: Delegation request
    R->>D: Create or attach owned session
    D-->>H: Versioned delegation result
```

**Reconnect rule.** A new relay connection negotiates a new epoch and invalidates old handles. Automatic reconnect does not imply automatic state continuity.

**Delegation rule.** Worktree and harness ownership remain explicit, and a delegated result is applied only if its identity still matches the requesting session.

---

**Immutable source references:** [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
