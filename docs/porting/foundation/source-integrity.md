# Source Integrity

Checkout and compiler defaults must not silently change source files, compatibility fixtures, or the behavior being measured.

**Source conventions.**

- LF line endings are explicit for the source checkout.
- Pinned test inputs retain their bytes.
- Compiler diagnostics and target conditionals are audited at the owning component.
- Generated files are distinguished from source files.

```mermaid
flowchart LR
    Checkout[Controlled checkout] --> Attributes[Line-ending attributes]
    Attributes --> Compiler[Audited compiler configuration]
    Compiler --> Tests[Unmodified compatibility inputs]
    Tests --> Evidence[Reproducible evidence]
```

**Compatibility rule.** Normalizing a fixture until a test passes changes the test rather than the implementation. Integrity checks therefore belong before behavioral comparisons.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Upstream architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
