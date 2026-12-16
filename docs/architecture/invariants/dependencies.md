# Dependency Invariants

Allowed dependencies point toward contracts and pure components. A pure component must not acquire a reverse dependency on the application host.

**VM dependencies.** `romacs-vm` reaches display functionality through `romacs-display-protocol`, owned input from `romacs-layout-input`, and host traits. It depends on no renderer, layout engine, font, video, or webview crate.

**Pure components.** Display protocol, layout input, layout, face, font, model, and regex contain no evaluator. Store and core keep editor state and turn primitives independent of evaluation and presentation.

```mermaid
flowchart LR
    VM[VM] --> Protocol[Display protocol]
    VM --> HostTraits[Host traits]
    Host[Application host] --> Protocol
    Host --> Layout[Pure layout]
    Layout --> Scene[Scene and renderer contracts]
    Protocol -. no evaluator .-> Layout
```

**Review test.** A new dependency is acceptable only when the dependent component already owns the concern represented by that dependency.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
