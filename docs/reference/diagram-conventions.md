# Diagram Conventions

The diagrams are models of ownership and information flow. Their notation stays consistent across Architecture and Porting.

| Notation | Meaning |
| --- | --- |
| Component and dependency graph | Data, control, or ownership relationships between components |
| Decision branch | Alternative conditions and their explicit outcomes |
| Sequence diagram | Time-ordered messages between owners |
| State diagram | Explicit lifecycle states and transitions |
| Dotted relationship | A constraint or non-implication, not a data flow |
| Table | A comparison of responsibilities, inputs, outputs, or evidence |
| Proportion comparison | Exact proportions from one pinned evidence record |

<ArchifyDiagram name="reference-diagram-conventions" />

**Reading method.** Identify the owners first, then the data or message crossing the boundary, and finally the failure or stale-result path. A diagram omits implementation detail only when the accompanying text defines that detail.
