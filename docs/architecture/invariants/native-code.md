# Native Code Invariants

Native mechanisms must preserve the shared contracts and make unsafe or platform-specific assumptions visible.

- Every unsafe Rust site carries a `// SAFETY:` justification and declares its reason through the unsafe ratchet.
- Architectural-smell totals do not grow silently beyond their enforced baseline.
- Native dependencies are explicit rather than hidden runtime compatibility layers.
- Library and endpoint resolution use controlled search and access rules.
- Path, identity, and file behavior retain their native semantics instead of being silently reduced to another platform's rules.
- Replacement of a resource or transport mechanism preserves security, consistency, and lifecycle guarantees.

**Review principle.** Conditional compilation selects a mechanism; it does not redefine the contract. A native implementation must explain how its ownership and failure behavior map to the shared design.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
