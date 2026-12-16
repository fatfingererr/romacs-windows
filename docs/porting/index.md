# Native Windows Design

The Windows design adapts native mechanisms beneath the shared Romacs contracts. It is a capability-oriented guide: path representation, identity, files, memory, processes, display, and agents each have a dedicated design boundary.

```mermaid
flowchart TD
    Principles[Porting principles] --> Foundation[Paths, build, and memory]
    Foundation --> Runtime[Identity, files, and VM runtime]
    Runtime --> GUI[Window, input, and display host]
    Runtime --> Processes[Native process runtime]
    Processes --> Agents[Agent and local-service contracts]
    GUI --> Matrix[Immutable capability matrix]
    Agents --> Matrix
```

**Learning path.**

1. [Porting Principles](/porting/principles) defines what must remain unchanged.
2. [Decision Rules](/porting/decision-rules) explains how a native mechanism is selected.
3. [Foundation](/porting/foundation/) covers paths, build inputs, compilation, allocation, and protocols.
4. [Native Runtime](/porting/runtime/) covers identity, files, source registration, stack behavior, and Lisp compatibility.
5. [Graphical Host](/porting/gui/) covers windows, fonts, input, saving, and display integration.
6. [Processes](/porting/processes/) covers completion, creation, events, synchronous calls, and recovery.
7. [Agents](/porting/agents/) covers stdio hosts, local services, persistence, replay, and lifecycle.
8. [Capability Matrix](/porting/capability-matrix) ties implementation statements to an immutable commit.

**Static reading rule.** Each implementation statement refers to a full commit hash. A design contract and evidence of its implementation are different kinds of statement.

---

**Immutable source references:** [Windows design baseline at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md); [Shared architecture at 7335923d](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md).
