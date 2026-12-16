# Native Semantic Capabilities

Path representation, identity, replacement, locking, time zones, and library loading form separate capabilities beneath editor operations.

| Capability | Native mechanism | Preserved editor concern |
| --- | --- | --- |
| Path representation | WTF-8 conversion at host boundaries | Lossless file identity |
| File identity | 128-bit file identifier | Stable identity across operations |
| User identity | SID | Correct principal comparison |
| Replacement | `ReplaceFileW` with ACL and stream handling | Safe save semantics |
| Locking | Conservative editor lock behavior | Competing-writer protection |
| Time zones | ICU history and Windows future rules | Consistent displayed and computed time |
| Libraries | Constrained DLL resolution and `libffi` | Reproducible foreign calls |

**Composition rule.** Lisp consumes these capabilities without duplicating platform branches across modes. Each native operation has its own failure and recovery contract.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
