# Clipboard and Pointer Input

Clipboard and mouse events use the same command and editor-state paths as other input, with native translation confined to the host.

| Native event | Host translation | Editor destination |
| --- | --- | --- |
| Clipboard text or data | Native clipboard decoding | Yank or clipboard-related command |
| Pointer motion | Window and coordinate mapping | Cursor or hover behavior |
| Button and wheel events | Mouse event record | Lisp keymap or command path |
| Selection gesture | Text and window coordinates | Mark, point, and region policy |

**Ownership rule.** The host does not write directly to a buffer. Lisp policy determines the command effect, and buffer claims govern mutation.

**Coordinate rule.** Native coordinates are translated into the shared window and display model before editor behavior consumes them.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md).
