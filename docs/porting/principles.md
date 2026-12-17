# Porting Principles

Porting preserves the Romacs machine and its observable contracts while replacing platform mechanisms. The goal is not a second editor with Windows-only behavior.

| Principle | Design meaning |
| --- | --- |
| Romacs first | Keep evaluator, editor, display, process, and service semantics aligned with the shared machine |
| Rust first | Place native mechanisms inside existing Rust ownership boundaries |
| Native Windows first | Use Windows path, SID, ACL, file, memory, process, and I/O facilities directly |
| Minimalism first | Add the smallest capability that satisfies an existing contract |

**Runtime independence.** A running editor does not require WSL, MSYS2, or Cygwin. A build utility and a runtime compatibility layer are different dependency classes.

**Semantic independence.** Native replacement does not permit a hidden allocator change, weaker security, a second process model, or a false success result.

**Lisp stability.** Platform checks belong beneath native capabilities so modes and commands do not accumulate separate Windows policy.

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [Shared architecture](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
