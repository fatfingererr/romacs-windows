# Compatibility Invariants

The compatibility corpus and intentional differences must remain auditable rather than being shaped to fit an implementation.

**Pinned tests.** The GNU test tree remains byte-identical at its pin except for declared exclusions. Verification derives from observable Lisp and command behavior.

**Declared divergence.** An intentional difference receives an individual file under `ledger/divergences/`, explaining the behavior and rationale.

**Honest failure.** An operation that cannot meet its contract reports an error. It does not return success after performing weaker or different semantics.

<ArchifyDiagram name="architecture-invariants-compatibility" />

---

<small>See more: [Romacs architecture](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
