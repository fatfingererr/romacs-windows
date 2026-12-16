# Replay and Reattachment

Reattachment reconstructs an attachment from durable journal state and a fresh connection epoch rather than assuming the previous client state is valid.

```mermaid
sequenceDiagram
    participant E as Editor attachment
    participant H as Persistent host
    participant J as Journal
    E->>H: Attach with agent identity
    H->>H: Validate owner and endpoint epoch
    H->>J: Read durable session sequence
    J-->>H: Events and checkpoint
    H-->>E: Snapshot plus ordered replay
    E->>E: Reconcile UI and invalidate old handles
    E->>H: Begin requests in attachment epoch
```

**Replay rule.** Events are ordered and identifiable, allowing reconstruction without duplicating user-visible effects.

**Reconciliation rule.** Old attachment handles and in-flight requests do not silently carry into a new epoch. The client distinguishes durable session state from ephemeral connection state.

---

**Immutable source references:** [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
