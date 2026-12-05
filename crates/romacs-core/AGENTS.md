# crates/romacs-core

The editor core: the `Lisp` and `Core` seam a swappable Lisp client runs behind, and pure editor modules split out of `romacs-vm`.

## Boundary

- Core is no Vm2: each subsystem (claims, waits, and later buffers, windows, input, processes, display) is its own small state struct with pure transitions, composed only at the top-level shell. No god struct, no grab-bag context; pass narrow data.
- Safe Rust: `#![forbid(unsafe_code)]`, and every leaf moved in from `romacs-vm` stays under it. No micro-crates: leaves are modules here.
- Never depends on `romacs-vm` (`cargo tree -p romacs-core`). Editor objects cross the seam as ids (`BufferId`, `TurnId`); the client keeps its Lisp values.

## Contracts

- `Lisp::run` and `Lisp::resume` run one turn until it ends (`Step::Done`) or parks at a `Wait`, never blocking the core. The core allocates `TurnId`s.
- `Core::claim` is the write path until buffers move into the core: one writer turn per buffer, held until the turn ends; other writers queue in order (`claims`). An indirect buffer is claimed through its base.

## Tests

- `cargo test --offline -p romacs-core` runs `claims` and `crates/romacs-core/tests/stub_client.rs`: typing, a waiting command, a queued second writer and the commit, through the seam with a stub client.
- `cargo test --offline -p romacs-vm --test bidi_paragraph` checks `current-bidi-paragraph-direction` against pinned GNU.
