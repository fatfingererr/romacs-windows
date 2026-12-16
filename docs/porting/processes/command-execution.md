# Command Execution

Executable lookup, shell invocation, batch files, and the null device are separate cases with explicit semantics.

| Request | Execution rule |
| --- | --- |
| Native executable | Resolve and launch without injecting a shell |
| `cmd` built-in | Invoke the shell required by that semantics |
| Batch file | Use the Windows batch execution contract |
| Null device | Route through the shared `null-device` abstraction |
| Development command | Use native process APIs without POSIX wrappers |

**Shell rule.** `cmd` is used when requested behavior requires it, not as a universal launcher. `sh` is not a hidden runtime dependency.

**Argument rule.** Command-line quoting and executable resolution are handled by the native boundary rather than by concatenating an ambiguous command string in Lisp.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
