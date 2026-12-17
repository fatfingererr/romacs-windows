# Host Integration Contract

The host translates native mechanisms into shared editor and display contracts rather than implementing a Windows-specific editor core.

| Native input or resource | Shared destination |
| --- | --- |
| Window and keyboard events | Application host and VM command loop |
| IME composition | Text composition and command boundaries |
| Clipboard and pointer events | Ordinary Lisp-visible editor operations |
| Windows fonts | Font discovery, fallback, and layout |
| Native window surface | Display runtime and `wgpu` |
| File operations | Native path, ACL, lock, backup, and replacement capabilities |

**Ownership rule.** The host owns native events and surface resources. The VM owns Lisp-visible state. The render thread owns presentation execution.

**No parallel model.** Native input does not mutate buffers through a private path that bypasses commands, claims, or snapshots.

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [Shared architecture](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
