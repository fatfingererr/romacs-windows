# Canonical Paths

Path conversion is idempotent: crossing a native or protocol boundary repeatedly does not change which file a path identifies.

```mermaid
flowchart LR
    Input[Encoded or native input] --> Boundary[One canonical path boundary]
    Boundary --> Decode[Context-aware percent decoding]
    Decode --> Native[Native path representation]
    Native --> Lossless[Encode and decode without drift]
    Lossless --> Boundary
```

**Design rules.**

- Distinguish path syntax from arbitrary text.
- Decode only in the path context that owns the encoding.
- Preserve native separators, case behavior, and namespace rules.
- Make repeated conversion idempotent.
- Keep conversion out of ad hoc Lisp string manipulation.

**Failure rule.** Invalid or unrepresentable input produces an error rather than a lossy substitution that could address another file.

**Verification shape.** Lossless conversion, repeated-conversion, encoded-separator, and canonical-identity cases exercise the same boundary.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
