# Agent Endpoint Layout

Persistent runtime endpoints use short, private, per-user paths so socket names remain within the Windows `AF_UNIX` endpoint-length limit.

```text
%LOCALAPPDATA%\romacs\agents\<agent-identity>\
    control.sock
    route.json
    journal...
```

**Design rationale.** A controlled base directory keeps the complete endpoint below the 107-byte boundary and centralizes ACL and cleanup policy.

**Layout rules.**

- Derive identity without embedding long user-controlled paths.
- Secure the per-user directory and route files.
- Keep control, discovery, and durable records distinguishable.
- Include endpoint and epoch identity in reattachment checks.
- Remove stale runtime files only after ownership validation.

**Security relationship.** A short path improves reachability, not authorization; same-user access checks remain mandatory.

---

**Immutable source references:** [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
