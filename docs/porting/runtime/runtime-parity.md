# Runtime Parity

Runtime parity compares garbage collection, evaluation, reading, compilation, and primitive behavior against the same contracts on the reference platform.

| Layer | Parity concern |
| --- | --- |
| Object memory | Rooting, object lifetime, and collection |
| Reader | Lisp datum construction and nesting behavior |
| Evaluator | Sequential semantics, special forms, and conditions |
| Compiler | Equivalent forms and bounded native execution |
| Primitives | Return values, mutation, and error behavior |
| Load path | Same Lisp definitions and initialization order |

**Method.** Compare observable behavior through shared tests rather than comparing internal implementation details. Windows mechanisms may differ where the Lisp-visible result remains equivalent.

**Failure coverage.** Deep input, resource exhaustion, invalid data, and cleanup paths belong to parity evidence alongside successful evaluation.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Upstream architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
