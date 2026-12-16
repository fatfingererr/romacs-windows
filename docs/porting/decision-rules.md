# Native Decision Rules

Every platform adaptation can be evaluated by tracing the shared contract to the native mechanism and back to observable behavior.

```mermaid
flowchart LR
    Contract[Shared Romacs contract] --> Mechanism{Native mechanism can preserve it?}
    Mechanism -->|Yes| Implement[Implement behind existing boundary]
    Mechanism -->|No| Optional{Can capability remain optional?}
    Optional -->|Yes| Absent[Report actionable absence]
    Optional -->|No| ContractChange[Explicit contract-level design review]
    Implement --> Verify[Behavior and failure evidence]
    Absent --> Verify
```

**Acceptable outcomes.** Implement equivalent semantics, expose an honest absence for an optional capability, or change the shared contract deliberately.

**Unacceptable outcomes.** Silent semantic reduction, hidden emulation, a parallel runtime introduced for convenience, or success without the requested effect.

**Evidence rule.** Tests include positive behavior plus rejection, cancellation, cleanup, security, and recovery. A compile result alone is not a semantic proof.

---

**Immutable source references:** [Shared architecture at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
