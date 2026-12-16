# Home-directory Semantics

Home-directory resolution is a native identity capability shared by Lisp and native components.

**Resolution contract.** Determine the user's profile through the Windows identity boundary and expose one consistent expansion rule.

**Avoided assumptions.** A Unix passwd database, a hard-coded profile path, or an arbitrary launcher environment does not define the user's home.

```mermaid
flowchart LR
    Identity[Windows user identity] --> Profile[Native profile resolution]
    Profile --> Expand[Shared home expansion]
    Expand --> Lisp[Lisp file operations]
    Expand --> Native[Native state locations]
```

**Consistency rule.** Lisp expansion and native state storage derive from the same resolved identity so different subsystems do not select different profile directories.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
