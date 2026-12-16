# Core Application and Editor

These locations implement the application host, Lisp machine, versioned editor state, snapshots, allocator, and Lisp runtime.

| Area | Location |
| --- | --- |
| GUI, batch, startup, world image, timers, paint loop | `crates/romacs-vm-gui` |
| VM, reader, evaluator, compiler, GC, primitives, buffers, commands | `crates/romacs-vm` |
| Versioned text, properties, markers, overlays, undo, transactions | `crates/romacs-store` |
| Turns, waits, claims, pure editor modules | `crates/romacs-core` |
| Rooting types | `crates/romacs-brand` |
| Snapshot types and derive support | `crates/romacs-snapshot`, `crates/romacs-snapshot-derive` |
| Allocator | `crates/romacs-allocator` |
| GNU and Romacs Lisp | `lisp/` |
| Runtime data | `etc/` |

**Navigation rule.** Start with the owner named here, then follow its input and output contracts. Avoid implementing store behavior in the host or display policy in the VM merely because those binaries are convenient entry points.

---

**Immutable source references:** [Core crates at d82d94c3](https://github.com/romacs-org/romacs/tree/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates); [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
