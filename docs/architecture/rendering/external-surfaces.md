# External Surfaces

An external surface lets another process produce frames without gaining access to VM memory or a Romacs surface's internal ownership.

```mermaid
flowchart LR
    Producer[External frame producer] --> Wire[Versioned wire records]
    Wire --> Import[Resource import and validation]
    Import --> Runtime[Display runtime]
    Runtime --> GPU[Renderer device]
    Producer -. lifetime and epoch .-> Import
```

**The transport contract defines:** shared-resource lifetime, producer and consumer synchronization, device compatibility, bounded queues, failure recovery, and stream ownership.

**No direct drawing.** A producer supplies data or importable resources. The display runtime owns composition into Romacs.

**Failure isolation.** A stalled producer cannot block the main VM. An invalid resource or ended epoch is rejected and reported rather than leaving a partially adopted frame.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
