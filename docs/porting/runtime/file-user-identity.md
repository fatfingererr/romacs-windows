# File and User Identity

Stable identity uses native identifiers rather than approximations borrowed from another operating system.

| Identity | Windows representation | Purpose |
| --- | --- | --- |
| File | 128-bit file identifier | Detect the same file across path and replacement operations |
| User | Security identifier (SID) | Compare principals and construct ACLs |
| Source | Generation-tagged source key | Distinguish lifetime incarnations |
| Service | Endpoint plus epoch | Reject handles from an earlier service instance |

**File path is not file identity.** Renames, replacement, and namespace behavior make string comparison insufficient for correctness.

**User name is not principal identity.** Authorization uses the SID associated with the native security context.

**Boundary rule.** Native identifiers remain in capability code; Lisp receives stable abstractions rather than reconstructing them from display strings.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Service contract at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md).
