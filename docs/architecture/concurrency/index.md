# Concurrency and Responsiveness

Romacs keeps Lisp-visible semantics sequential while allowing independent work to run elsewhere. The correct mechanism follows from ownership, not from a general preference for threads.

<ArchifyDiagram name="architecture-concurrency-index" />

**Reading path.**

1. [Concurrency Mechanisms](/architecture/concurrency/mechanisms)
2. [Parking](/architecture/concurrency/parking)
3. [Buffer Claims](/architecture/concurrency/buffer-claims)
4. [Worker Isolation](/architecture/concurrency/worker-isolation)
5. [Process and Render Execution](/architecture/concurrency/process-render)
6. [Concurrency Design Checks](/architecture/concurrency/design-checks)

---

<small>See more: [Romacs architecture](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
