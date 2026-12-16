# Compatibility Invariants

The compatibility corpus and intentional differences must remain auditable rather than being shaped to fit an implementation.

**Pinned tests.** The GNU test tree remains byte-identical at its pin except for declared exclusions. Verification derives from observable Lisp and command behavior.

**Declared divergence.** An intentional difference receives an individual file under `ledger/divergences/`, explaining the behavior and rationale.

**Honest failure.** An operation that cannot meet its contract reports an error. It does not return success after performing weaker or different semantics.

```mermaid
flowchart LR
    Expected[Expected GNU behavior] --> Test[Compatibility test]
    Implementation[Romacs implementation] --> Test
    Test --> Match{Observable match?}
    Match -->|Yes| Pass[Verified behavior]
    Match -->|No| Decision{Intentional difference?}
    Decision -->|Yes| Record[Divergence record and test]
    Decision -->|No| Fix[Correct the implementation]
```

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
