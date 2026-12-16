# GUI Save Integration

A graphical save command composes the native path, identity, ACL, lock, backup, and replacement capabilities into one editor operation.

```mermaid
flowchart TD
    Command[Save command] --> Path[Canonical native path]
    Path --> Lock[Check editor and sharing locks]
    Lock --> Write[Write and validate complete output]
    Write --> Backup[Preserve required backup]
    Backup --> Replace[Replace with ACL and stream handling]
    Replace --> Result{Committed?}
    Result -->|Yes| Snapshot[Publish new editor and display state]
    Result -->|No| Error[Report failure and recovery state]
```

**Success means the whole contract succeeded.** A primary-stream write without required metadata or recovery behavior is not equivalent.

**User-visible failure.** Permission, sharing, lock, and replacement failures remain distinguishable enough to guide recovery.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
