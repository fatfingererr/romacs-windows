---
layout: home

hero:
  name: Romacs for Windows
  text: A native Lisp machine, explained visually
  tagline: Progressive design guides for the Rust and Emacs Lisp runtime, immutable GPU display, process ownership, and native Windows capabilities.
  actions:
    - theme: brand
      text: Start with the system
      link: /architecture/
    - theme: alt
      text: Explore Windows design
      link: /porting/
    - theme: alt
      text: Read the source baseline
      link: /reference/source-baseline

features:
  - title: One concept per page
    details: Follow short, focused pages from system layers to ownership, protocols, native mechanisms, and verification.
  - title: Diagrams before details
    details: Flowcharts, sequence diagrams, state diagrams, and decision tables show how each contract works.
  - title: Rust and Emacs Lisp
    details: Understand why Rust owns the machine while Emacs Lisp owns commands, modes, policy, and extensibility.
  - title: Immutable references
    details: Source citations use full commit hashes and GitHub permalinks, separating design contracts from rolling branch state.
---

**Two complementary guides.**

[Architecture](/architecture/) explains the shared Romacs machine: evaluation, editor state, snapshots, concurrency, rendering, services, and invariants.

[Porting](/porting/) explains the native Windows mechanisms beneath those contracts: paths, SIDs, ACLs, files, memory, windows, processes, and agents.

**Choose a path.** New readers begin with [System Layers](/architecture/system-layers). Readers focused on Windows begin with [Porting Principles](/porting/principles). Maintainers can jump to the [Immutable Capability Matrix](/porting/capability-matrix) or [Docs-only Git Workflow](/development/git-workflow/).
