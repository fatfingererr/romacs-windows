# GUI Verification Contract

GUI evidence exercises integrated behavior rather than treating individual primitives as proof of the whole editor.

| Evidence layer | Required cases |
| --- | --- |
| Window and surface | Creation, presentation, resize, and recovery |
| Text and fonts | Latin, CJK, fallback, metrics, and caret |
| IME | Composition, commit, cancellation, and command boundaries |
| Clipboard and pointer | Data decoding, selection, coordinates, and commands |
| Editing | Claims, undo, snapshots, and display consistency |
| Saving | ACLs, locks, backups, replacement, and failure recovery |
| Performance | Responsive input and bounded frame queues |

**Evidence scope.** Each layer has its own observable result. A window opening does not prove input correctness, and an editing scenario does not prove every native service or release artifact.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Upstream architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
