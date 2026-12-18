# Display Host Boundary

The application host translates native events and surfaces into shared contracts. Platform details terminate at this edge instead of forming a second editor model.

<ArchifyDiagram name="architecture-rendering-host-boundary" />

**Input side.** Keyboard, composition, clipboard, and pointer events become ordinary VM commands or editor operations.

**Output side.** The host owns the native surface and connects it to the display runtime. Fonts, GPU selection, and window behavior stay outside the evaluator.

**Portability rule.** A native mechanism may change event representation or surface ownership, but not buffer claims, Lisp-visible commands, or snapshot immutability.

---

<small>See more: [Romacs architecture](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
