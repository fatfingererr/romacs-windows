# Tests and Governance

Test and governance locations preserve observable behavior and enforce architectural constraints.

| Area | Location |
| --- | --- |
| Pinned GNU tests | `test/gnu/` |
| Romacs ERT, primitive, integration tests | `test/romacs/` |
| Bundled package tests | `test/packages/` |
| Benchmark inputs | `test/bench/` |
| Harness crates | `crates/romacs-infra`, `crates/romacs-gui-oracle`, `crates/romacs-test-fonts` |
| Commands, support modules, tool tests | `tools/` |
| Pins, censuses, divergences | `ledger/` |
| Packaging | `nix/`, `flake.nix` |
| Source documentation | `doc/` |

**Governance as code.** Pins, derived-file checks, unsafe declarations, and smell ratchets make architecture review repeatable. A contract change belongs with its tests and ledger updates rather than with prose alone.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
