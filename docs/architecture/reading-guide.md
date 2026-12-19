# Architecture Reading Guide

The detailed chapters answer different questions. Reading them in dependency order avoids treating a mechanism as an isolated trick.

<ArchifyDiagram name="architecture-reading-guide" />

- For a guided introduction, begin with [Immutable Frames in Romacs](/architecture/learning-from-emacs) and [The Romacs Execution Environment](/architecture/execution-environment).
- Start with [Rust Machine](/architecture/runtime/rust-machine) and [Emacs Lisp](/architecture/runtime/emacs-lisp) for the responsibility split.
- Continue to [Turns and Waits](/architecture/runtime/turns-and-waits) and [Buffer Claims](/architecture/concurrency/buffer-claims) for execution semantics.
- Follow [Frame Pipeline](/architecture/rendering/frame-pipeline) to understand presentation.
- Use [Boundary Selection](/architecture/services/boundary-selection) before adding native or foreign integrations.
- Finish with [Change Checklist](/architecture/invariants/change-checklist) when modifying the system.

---

<small>See more: [Romacs architecture](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
