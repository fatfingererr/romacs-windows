# Native Windows Design

The Windows design adapts native mechanisms beneath the shared Romacs contracts. It is a capability-oriented guide: path representation, identity, files, memory, processes, display, and agents each have a dedicated design boundary.

<ArchifyDiagram name="porting-index" />

**Learning path.**

1. [Porting Principles](/porting/principles) defines what must remain unchanged.
2. [Decision Rules](/porting/decision-rules) explains how a native mechanism is selected.
3. [Foundation](/porting/foundation/) covers paths, build inputs, compilation, allocation, and protocols.
4. [Native Runtime](/porting/runtime/) covers identity, files, source registration, stack behavior, and Lisp compatibility.
5. [Lisp Nesting Depth](/porting/lisp-depth/) covers how deep and how wide a form may be, compared with GNU Emacs and Neomacs, and the count that decides it.
6. [Graphical Host](/porting/gui/) covers windows, fonts, input, saving, and display integration.
7. [Processes](/porting/processes/) covers completion, creation, events, synchronous calls, and recovery.
8. [Agents](/porting/agents/) covers stdio hosts, local services, persistence, replay, and lifecycle.
9. [Capability Matrix](/porting/capability-matrix) ties implementation statements to an immutable commit.

**Static reading rule.** Each implementation statement refers to a full commit hash. A design contract and evidence of its implementation are different kinds of statement.

---

<small>See more: [Windows design baseline](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [Shared architecture](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
