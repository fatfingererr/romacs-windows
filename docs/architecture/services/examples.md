# Service Examples

Existing service shapes illustrate why one process model does not fit every capability.

| Example | Independent concern | Lifetime lesson |
| --- | --- | --- |
| Browser helper | CEF runtime and external frame production | Failure isolated from the VM |
| Agent host | Harness supervision and journal protocol | Explicit attachment and session ownership |
| Keeper | Retained children and descriptors | Deliberate persistence across editor restarts |
| One-shot converter | Bounded stdin/stdout transformation | Exit status completes one request |

```mermaid
flowchart TD
    Editor[Editor] --> Child[Editor-child service]
    Editor --> Keeper[Keeper]
    Keeper --> Persistent[Kept service]
    Editor --> OneShot[One-shot stdio process]
    Editor --> External[User-managed service]
```

**Ownership is declared.** An editor child ends with the editor, a kept service survives by design, and a user-managed service is discovered rather than spawned by a hidden supervisor.

---

**Immutable source references:** [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
