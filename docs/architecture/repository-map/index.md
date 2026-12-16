# Repository Map

The repository map connects architectural responsibilities to source locations. Each page focuses on one part of the tree so a change can begin at its actual owner.

```mermaid
flowchart TD
    Core[Core application and editor] --> Display[Display and content]
    Core --> Execution[Execution and integration]
    Display --> Tests[Tests and governance]
    Execution --> Tests
    Tests --> Top[Top-level contract]
    Top --> Docs[Documentation branch]
```

**Reading path.**

- [Core Application and Editor](/architecture/repository-map/core)
- [Display and Content](/architecture/repository-map/display)
- [Execution and Integration](/architecture/repository-map/execution)
- [Tests and Governance](/architecture/repository-map/tests-governance)
- [Top-level Structure](/architecture/repository-map/top-level)
- [Documentation Branch](/architecture/repository-map/docs-branch)

All source links in this chapter are pinned to immutable commits rather than branch names.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
