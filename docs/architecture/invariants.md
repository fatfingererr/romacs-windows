# Architectural Invariants

Invariants are the constraints that keep local changes from eroding the architecture. A feature is not complete if it works by breaking ownership, dependency, compatibility, or lifecycle guarantees.

## Dependency invariants

- `romacs-vm` reaches display functionality only through `romacs-display-protocol`, the snapshot types in `romacs-layout-input`, and host traits.
- The VM depends on no renderer, layout engine, font, video, or webview crate.
- `romacs-display-protocol`, `romacs-layout-input`, `romacs-layout`, `romacs-face`, `romacs-font`, `romacs-model`, and `romacs-regex` contain no evaluator and are testable without a VM.
- `romacs-store` and `romacs-core` keep editor state and turn primitives independent of evaluation and presentation.

New dependencies should point toward contracts and pure components, not from pure components back to the application host.

## Ownership invariants

- Lisp-visible mutation occurs on the state owner at a defined sequential boundary.
- A buffer mutation requires the corresponding write claim.
- Rendering consumes immutable snapshots and does not mutate editor state.
- Worker VMs receive frozen inputs and return messages rather than sharing arbitrary mutable objects.
- External services own their runtime and state; they never directly access VM memory, buffers, or Lisp objects.
- Every asynchronous request defines cancellation, timeout, stale-result, and failure behavior.

## Compatibility invariants

The pinned GNU test suite remains byte-identical except for declared exclusions. A deliberate behavioral difference from GNU is recorded as an individual file under `ledger/divergences/`.

GNU is a source of expected behavior, not a reason to copy its internal architecture. Compatibility should be demonstrated through tests at the Lisp and command boundaries. An unsupported operation must fail honestly; a compatibility shortcut must not report success without performing the requested semantics.

## Native code invariants

Every unsafe Rust site carries a `// SAFETY:` justification, and a new site declares its reason through the repository's unsafe ratchet. Architectural smells are held below their merge-base totals rather than allowed to grow silently.

Platform mechanisms must preserve the same contracts as the shared design. In particular:

- native dependencies must be explicit rather than hidden runtime compatibility layers;
- library and endpoint resolution must not create uncontrolled search or access paths;
- path, identity, and file-operation semantics must not be silently reduced to another platform's rules;
- platform replacement of a transport or resource mechanism requires the same security, consistency, and lifecycle guarantees.

## Service invariants

A service remains optional, bounded, supervised, and independently packaged. The core build must succeed without its foreign runtime. A service failure is reported as an event or structured error and must not crash or indefinitely stall the main VM.

A service restart creates a new epoch. Old handles are invalid, and clients reconcile state explicitly.

## Change checklist

An architecture-changing patch should include:

1. the affected ownership and dependency boundaries;
2. the contract or invariant that permits the change;
3. tests that exercise behavior across the boundary;
4. an explicit implementation status when the mechanism is platform-specific;
5. a divergence record when GNU-visible behavior intentionally changes;
6. updated documentation when a component, top-level directory, or service contract changes.

## Sources

- [Upstream invariants and checks](https://github.com/romacs-org/romacs/blob/master/ARCHITECTURE.md)
- [Service invariants](https://github.com/fatfingererr/romacs-windows/blob/windows/master/CONTRACT.md)
