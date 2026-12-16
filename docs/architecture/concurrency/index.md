# Concurrency and Responsiveness

Romacs keeps Lisp-visible semantics sequential while allowing independent work to run elsewhere. The correct mechanism follows from ownership, not from a general preference for threads.

```mermaid
flowchart TD
    Work[Work item] --> Mutate{Mutates arbitrary Lisp state?}
    Mutate -->|Yes| Owner[Owning VM]
    Mutate -->|No| Frozen{Consumes frozen input?}
    Frozen -->|Yes| Isolate[Worker VM or native component]
    Frozen -->|No| Runtime{Independent runtime or failure domain?}
    Runtime -->|Yes| Service[External process]
    Runtime -->|No| Host[Narrow host-owned execution]
```

**Reading path.**

1. [Concurrency Mechanisms](/architecture/concurrency/mechanisms)
2. [Parking](/architecture/concurrency/parking)
3. [Buffer Claims](/architecture/concurrency/buffer-claims)
4. [Worker Isolation](/architecture/concurrency/worker-isolation)
5. [Process and Render Execution](/architecture/concurrency/process-render)
6. [Concurrency Design Checks](/architecture/concurrency/design-checks)

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
