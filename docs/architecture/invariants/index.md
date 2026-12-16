# Architectural Invariants

Invariants make architectural intent enforceable. They constrain dependencies, state ownership, compatibility, native code, and service behavior.

```mermaid
flowchart TD
    Dependencies[Dependency rules] --> Ownership[Ownership rules]
    Compatibility[Compatibility rules] --> Ownership
    Ownership --> Native[Native-code rules]
    Ownership --> Services[Service rules]
    Native --> Checklist[Change checklist]
    Services --> Checklist
```

**Reading path.**

1. [Dependency Invariants](/architecture/invariants/dependencies)
2. [Ownership Invariants](/architecture/invariants/ownership)
3. [Compatibility Invariants](/architecture/invariants/compatibility)
4. [Native Code Invariants](/architecture/invariants/native-code)
5. [Service Invariants](/architecture/invariants/services)
6. [Change Checklist](/architecture/invariants/change-checklist)

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
