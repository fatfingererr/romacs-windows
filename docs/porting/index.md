# Native Windows Porting

The native Windows project is a downstream port of Romacs, not a wrapper around the Linux binary and not a new editor built behind a Windows shell. Its purpose is to preserve the Romacs Lisp machine, editor semantics, display boundaries, and service contracts while replacing platform mechanisms with native Windows implementations.

This section is a round-by-round engineering record. For the platform-independent design, read [Architecture](/architecture/).

## Porting principles

1. **Romacs First.** Preserve the existing Romacs architecture and observable behavior rather than inventing a Windows-specific editor model.
2. **Rust First.** Put native mechanisms in the existing Rust ownership and runtime boundaries; do not move core policy into scripts or external shims.
3. **Native Windows First.** Use Windows path, identity, security, file, memory, process, and I/O facilities directly.
4. **Minimalism First.** Add the smallest capability that satisfies the existing contract. Do not introduce a parallel subsystem merely to avoid adapting the current one.

A running installation must not require WSL, MSYS2, or Cygwin. Build-time utilities are a separate concern and must not become a hidden runtime dependency.

## Decision rule

When the shared implementation depends on a platform-specific mechanism, a round must choose one of these outcomes:

- implement the same contract through a native mechanism;
- keep the capability optional and report it as unavailable;
- propose an explicit contract-level change for review.

The research effort classifies changes by portability impact. An L4 or equivalent contract-level change requires advance approval; it cannot be slipped into an implementation as a convenience.

The following shortcuts are explicitly rejected:

- emulating POSIX `fork`, signals, or descriptor behavior with incomplete lookalikes;
- adding a second asynchronous runtime, process spawner, or service backend;
- replacing private local sockets with an unauthenticated TCP listener or named-pipe substitute;
- silently changing allocators, security checks, save semantics, or lifecycle ownership;
- returning success for an operation that did not perform the requested semantics.

## Status language

The task records use different levels of maturity. These distinctions matter:

- **Accepted, scoped:** the design and evidence were accepted for the stated round and boundaries. This is not automatically a release claim.
- **Validated preview:** the behavior was exercised end to end, but packaging, release qualification, or broader validation remains incomplete.
- **Review candidate:** the implementation or research package still requires the identified independent review or disposition.
- **Pending:** the capability is not implemented or its required design and verification are incomplete.

A passing research report is not the same thing as a published installer. The current source branch and its release artifacts remain authoritative for availability.

## Rounds

| Round | Scope | Recorded outcome |
| --- | --- | --- |
| [Tasks 001–003](/porting/foundation) | Paths, build environment, line endings, and compile audit | Accepted foundation work |
| [Task 004](/porting/foundation#task-004-native-compilation-boundaries) | Tree-sitter, Unix-only ownership, and temporary wait abstraction | Accepted native compilation boundaries |
| [Task 005](/porting/foundation#task-005-allocator-and-memory-policy) | jemalloc and shared file-heap constraints | Allocator retained; file heap remains pending |
| [Task 006](/porting/foundation#task-006-records-keeper-and-remote-boundaries) | Portable record types and optional keeper/remote capabilities | Accepted capability boundaries |
| [Tasks 007–010](/porting/runtime) | Security, files, source identity, native VM evaluation, stack growth, and Lisp parity | Accepted within the recorded test scope |
| [Task 011](/porting/editor) | Native GUI, fonts, IME, clipboard, input, and saving | Validated GUI developer preview; not a release |
| [T-PROC and T-HOME](/porting/processes) | Native process runtime, development workflows, home semantics, and hardening | Accepted within the recorded process scope |
| [T-AGENT-1 and T-AGENT-2](/porting/agents) | Editor-child agents, local sockets, relay, and delegation | Documented integration rounds; not a release claim |
| [T-AGENT-3](/porting/agents#t-agent-3-persistent-agents) | Persistent agents, reattachment, replay, and lifecycle hardening | Review candidate; independent review Round 2 remains pending |

## Cross-round invariants

Every round must preserve the following behavior:

- the VM remains independent of renderer, font, video, and webview implementation;
- Lisp-visible effects are applied by their owner at a sequential boundary;
- process, service, and agent lifetimes have explicit owners;
- private endpoints retain same-user access control and bounded protocols;
- unsupported facilities fail clearly and remain optional;
- compatibility evidence includes both positive cases and rejection, cleanup, cancellation, and recovery paths.

## Sources

- [Native Windows source and implementation status](https://github.com/fatfingererr/romacs-windows/blob/windows/master/README.md)
- [Shared Romacs architecture](https://github.com/fatfingererr/romacs-windows/blob/windows/master/ARCHITECTURE.md)
- [Service boundary contract](https://github.com/fatfingererr/romacs-windows/blob/windows/master/CONTRACT.md)
