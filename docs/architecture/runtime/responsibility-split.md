# Responsibility Split

Rust and Emacs Lisp are two parts of one machine. Their boundary is defined by ownership and performance, not by a distinction between the application and its plugins.

| Native machine responsibility | Lisp responsibility |
| --- | --- |
| Object representation and collection | Commands and modes |
| Reader, evaluator, compiler, and primitives | Keymaps and startup policy |
| Buffer and text operations | UI composition |
| Processes, timers, and host integration | Service orchestration |
| Syntax and layout infrastructure | User customization |

**Shared boundary.** Lisp calls native primitives with documented behavior. Rust evaluates Lisp and applies policy without taking ownership of user-level decisions.

**Design test.** A change belongs in Rust when it requires direct machine state or a hot native path. It belongs in Lisp when a user should be able to redefine its behavior without rebuilding the machine.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
