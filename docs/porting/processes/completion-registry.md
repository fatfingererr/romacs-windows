# Completion Registry

A process-level I/O completion port registry owns native registrations and converts completions into generation-checked Romacs events.

```mermaid
sequenceDiagram
    participant R as Process runtime
    participant C as IOCP registry
    participant H as Native handle
    participant V as Main VM
    R->>C: Register handle with source generation
    C->>H: Associate native completion
    H-->>C: Bytes, EOF, or error
    C->>C: Validate source and generation
    C-->>V: Channel, filter, or sentinel event
    V->>V: Apply visible effect at owner boundary
```

**Registry responsibilities** include registration lifetime, completion routing, cancellation, EOF, stale-source rejection, and cleanup.

**One registry.** Processes and compatible local sockets share the same completion model rather than introducing separate polling loops.

---

**Immutable source references:** [Shared architecture at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md).
