# Concurrency Mechanisms

Each execution mechanism has a distinct ownership model and communication contract.

| Mechanism | Ownership | Appropriate work |
| --- | --- | --- |
| Host-parked turn | Owning VM resumes at explicit points | Commands and asynchronous editor operations |
| Buffer write claim | Mutation serialized per buffer | Text edits and buffer-local transactions |
| Worker VM isolate | Frozen inputs and messages | Pure CPU-bound Elisp |
| Native thread | Narrow component-owned state | Rendering and bounded native engines |
| External process | Service-owned state and protocol | Foreign runtimes and independent lifetimes |

**Selection rule.** Arbitrary Lisp mutation stays on the owning VM. Immutable computation can move to an isolate or native component. Independent runtime state moves out of process.

**Composition rule.** Results return as data or messages. No mechanism obtains a hidden write path into another owner's state.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
