---
layout: home

hero:
  name: Romacs for Windows
  text: Architecture of a native Lisp machine
  tagline: Design documentation for the Rust and Emacs Lisp runtime, decoupled GPU display, process boundaries, and the native Windows compatibility effort.
  actions:
    - theme: brand
      text: Explore the architecture
      link: /architecture/
    - theme: alt
      text: Follow the porting rounds
      link: /porting/
    - theme: alt
      text: Download and verify
      link: /download

features:
  - title: Rust and Emacs Lisp
    details: Rust implements the machine and its performance-critical infrastructure. Emacs Lisp supplies commands, policy, modes, and user extensibility.
  - title: Responsive by construction
    details: Host-parked VM turns, per-buffer write claims, worker VM isolates, and immutable frame snapshots keep work separated and the display responsive.
  - title: Explicit system boundaries
    details: Pure libraries, the VM, the renderer, foreign C calls, and external services have distinct ownership and communication rules.
  - title: Native Windows adaptation
    details: The downstream port preserves Romacs semantics while adopting MSVC, winit, wgpu, Windows security, file, and process facilities.
---

## Two views of the project

[Architecture](/architecture/) explains the shared Romacs design: the Lisp machine, editor-state ownership, display protocol, concurrency model, and service boundaries. It is platform-independent and does not treat an upstream capability as proof of platform support.

[Porting](/porting/) records the native Windows compatibility work round by round. Each entry separates the goal, design choice, rejected shortcut, validation, and remaining limitation. Research candidates are not presented as accepted or released features.

For release artifacts, see [Download and Verification](/download). For this repository's unusually important branch and fetch rules, see the [docs-only Git workflow](/development/git-workflow).
