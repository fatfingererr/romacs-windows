# Display Failure and Backpressure

Presentation failures must not become editor-state failures. Backpressure favors fresh frames over an unbounded history of obsolete paints.

| Condition | Required response |
| --- | --- |
| New snapshot arrives before paint | Coalesce or drop superseded presentation work |
| External producer stalls | Keep the VM responsive and bound the wait |
| GPU or surface error | Report at host/display boundary and attempt defined recovery |
| Resource epoch ends | Reject old handles and reconcile |
| Queue approaches its limit | Apply explicit backpressure rather than unlimited allocation |

```mermaid
flowchart TD
    New[New snapshot] --> Check{Older paint queued?}
    Check -->|Yes| Drop[Drop superseded work]
    Check -->|No| Paint[Prepare paint]
    Drop --> Paint
    Paint --> Result{Surface valid?}
    Result -->|Yes| Present[Present]
    Result -->|No| Recover[Host recovery and error event]
```

The editor remains the source of state; recovery reconstructs presentation from a valid snapshot instead of asking the renderer to repair editor data.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
