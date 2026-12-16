# Boundary Selection

The boundary is selected from call duration, state ownership, failure domain, and runtime dependencies.

| Work | Boundary | Reason |
| --- | --- | --- |
| VM, buffers, search, display, per-key paths | In-process Rust | Direct machine state and hot path |
| Commands, modes, UI, policy | Emacs Lisp | Runtime extensibility |
| Short, pure call into stable C library | `libffi` C ABI | Bounded synchronous invocation |
| Stateful protocol, long call, foreign runtime | External service | Independent ownership and failure domain |

**C ABI warning.** A foreign call runs on the calling VM. A crash can terminate the process, and a slow call stalls that VM. Independent state or a language runtime therefore requires a service.

**Rust versus service.** Rust wins for always-present infrastructure, hot paths, and direct access to Lisp state. A service wins for an independent ecosystem or crash-prone engine.

---

**Immutable source references:** [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
