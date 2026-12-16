# Design Principles

The architecture is organized around ownership and observable semantics rather than around implementation convenience.

| Principle | Practical consequence |
| --- | --- |
| Rust owns the machine | Memory, parsing, protocols, hot paths, and supervision have native owners |
| Emacs Lisp owns policy | Commands and modes remain programmable without changing the native machine |
| Ownership is explicit | Claims, snapshots, messages, and service state replace ambiguous shared mutation |
| Waiting is not blocking | Parking and bounded asynchronous requests preserve unrelated editor work |
| Foreign runtimes stay outside | Optional ecosystems communicate through bounded protocols |
| Compatibility is observable | Lisp and command behavior is tested against GNU expectations |

**Why these rules compose.** A component can be replaced at one boundary without forcing a new execution model everywhere else. Native window events, for example, can change while Lisp commands and buffer claims retain the same semantics.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
