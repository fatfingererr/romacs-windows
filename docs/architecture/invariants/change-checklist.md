# Architecture Change Checklist

An architecture-changing patch should make its boundary, evidence, and documentation impact reviewable from the change itself.

1. Identify the affected ownership and dependency boundaries.
2. Name the contract or invariant that permits the change.
3. Add tests that exercise behavior across the boundary.
4. State the native mechanism without treating it as the shared contract.
5. Record intentional GNU-visible differences.
6. Update component, repository-map, and service-contract documentation affected by the change.

```mermaid
flowchart LR
    Change[Proposed change] --> Boundary[Boundary statement]
    Boundary --> Tests[Behavior and failure tests]
    Tests --> Divergence[Compatibility disposition]
    Divergence --> Docs[Contract documentation]
    Docs --> Review[Reviewable architecture change]
```

**Completion criterion.** The implementation, tests, and documentation tell the same ownership story. A feature that works by bypassing these boundaries is incomplete.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
