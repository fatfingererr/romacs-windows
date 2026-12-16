# Diagram Conventions

The diagrams are models of ownership and information flow. Their notation stays consistent across Architecture and Porting.

| Notation | Meaning |
| --- | --- |
| Left-to-right flowchart | Data or control moving through components |
| Top-to-bottom flowchart | A decision tree or layered capability |
| Sequence diagram | Time-ordered messages between owners |
| State diagram | Explicit lifecycle states and transitions |
| Dotted relationship | A constraint or non-implication, not a data flow |
| Table | A comparison of responsibilities, inputs, outputs, or evidence |
| Pie chart | Exact proportions from one pinned evidence record |

```mermaid
flowchart LR
    Owner[Owner] -->|bounded message| Boundary[Contract boundary]
    Boundary --> Receiver[Receiver]
    Receiver -. must not mutate .-> Owner
```

**Reading method.** Identify the owners first, then the data or message crossing the boundary, and finally the failure or stale-result path. A diagram omits implementation detail only when the accompanying text defines that detail.
