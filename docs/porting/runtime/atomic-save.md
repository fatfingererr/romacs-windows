# Atomic Save and Replace

Saving is a compound correctness operation involving content, replacement, ACLs, streams, backups, locks, and recovery.

```mermaid
sequenceDiagram
    participant E as Editor
    participant T as Temporary output
    participant F as Target file
    participant B as Backup
    E->>T: Write complete content and validate
    E->>F: Check identity, sharing, and editor lock
    E->>B: Preserve required backup
    E->>F: ReplaceFileW with preserved metadata
    alt Replacement succeeds
        F-->>E: Committed replacement
    else Replacement fails
        E->>B: Restore or retain recovery data
        E-->>E: Report honest failure
    end
```

**Metadata rule.** ACLs and alternate streams are part of the file operation. A successful primary-stream write alone does not establish save correctness.

**Lock rule.** Sharing and editor locks are observed rather than bypassed. Failure leaves a defined recovery path and an actionable error.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
