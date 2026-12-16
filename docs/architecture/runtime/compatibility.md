# Compatibility and Verification

Compatibility is demonstrated at Lisp and command boundaries. The internal machine may differ from GNU Emacs while observable behavior remains pinned and testable.

| Verification layer | Question answered |
| --- | --- |
| Pinned GNU tests | Does expected GNU behavior remain unchanged? |
| Declared exclusions | Is every omitted case explicit? |
| Romacs ERT and primitive tests | Do native primitives meet their Lisp contracts? |
| Integration tests | Do VM, store, process, and host contracts compose? |
| GUI checks | Do display and input behavior match the editor contract? |
| Divergence records | Is every intentional difference named and justified? |

**Change rule.** A compatibility fix cannot silently rewrite the pinned GNU corpus. A deliberate difference becomes an individual record under `ledger/divergences/`.

**Review questions.** Preserve sequential semantics, keep storage and presentation dependencies in their assigned layers, and test both successful behavior and the defined failure path.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
