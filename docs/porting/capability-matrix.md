# Immutable Capability Matrix

This matrix describes only the Windows source tree identified by commit `7335923d8dc3a059f3932af448654afa9accf460`. It is a snapshot of that tree, not a rolling status page.

| Capability shape at the pinned commit | Documented contract |
| --- | --- |
| Native editor | `winit`, `wgpu` on Vulkan, Windows fonts, CJK fallback, Microsoft IME, clipboard, and mouse |
| Lisp runtime | Shared evaluator, collector, reader, and compiler with stack growth for reader and compiler |
| Core Lisp evidence | 2,532 of 2,536 recorded cases agree with the Linux reference; four datum-conversion cases remain explicit differences |
| Tree-sitter | Grammars link into the executable without grammar DLL loading |
| Asynchronous processes | Native processes use Romacs select, channels, filters, and sentinels |
| Agent host | Editor-child `romacs-agent-host` over standard input and output |
| Live images | Fixed-address mappings are outside the pinned implementation; startup loads Lisp from source |
| Worker VMs | The shared file heap used by isolate startup is outside the pinned implementation |
| Direct C FFI | `libffi` and constrained DLL resolution are present; the foreign-call suite is not part of the recorded Windows evidence |
| Keeper, MCP relay, delegation, remote, browser | Not exposed as Windows capabilities in the pinned README |

**Usage.** Read each design page for the intended contract and use this matrix only for statements about the pinned implementation. A later source tree requires a new hash and a new evidence statement.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
