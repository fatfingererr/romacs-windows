# Repository Map

This map refers to the full Romacs source repository, not the `docs/windows` documentation branch. Use it to locate the owner of a subsystem before changing a contract or adding a dependency.

## Core application and editor

| Area | Location |
| --- | --- |
| GUI and batch binary, startup, loadup, world image, timers, and paint loop | `crates/romacs-vm-gui` |
| Main VM, reader, evaluator, compiler, collector, primitives, buffers, windows, frames, keymaps, and commands | `crates/romacs-vm` |
| Versioned buffer store, text properties, markers, overlays, undo, and transactions | `crates/romacs-store` |
| Turns, waits, buffer claims, and pure editor modules | `crates/romacs-core` |
| Rooting types | `crates/romacs-brand` |
| Snapshot types and derive support | `crates/romacs-snapshot`, `crates/romacs-snapshot-derive` |
| Allocator | `crates/romacs-allocator` |
| GNU and Romacs Lisp | `lisp/` |
| Runtime data read by Lisp | `etc/` |

## Display and content

| Area | Location |
| --- | --- |
| VM/display exchange | `crates/romacs-display-protocol` |
| Owned layout input and layout pass | `crates/romacs-layout-input`, `crates/romacs-layout` |
| Faces, themes, and fonts | `crates/romacs-face`, `crates/romacs-font` |
| Render thread, scene, and GPU drawing | `crates/romacs-display-runtime`, `crates/romacs-scene`, `crates/romacs-renderer-wgpu` |
| Images and 3D models | `crates/romacs-imaging`, `crates/romacs-model` |
| Icons and logo | `crates/romacs-icon-font`, `crates/romacs-logo` |
| PDF document engine | `crates/romacs-documents` |

## Execution and integration

| Area | Location |
| --- | --- |
| Tree-sitter grammars | `crates/romacs-vm/src/treesit/`, `crates/romacs-grammars` |
| Direct C FFI | `crates/romacs-vm/src/foreign/`, `lisp/romacs-foreign.el` |
| Interprocess records | `crates/romacs-record` |
| Keeper and long-lived session resources | `crates/romacs-keeper` |
| Browser helper and protocol staging | `crates/romacs-browser`, `crates/romacs-browser-proto` |
| Agents and MCP | `crates/romacs-mcp`, `lisp/agents/` |
| Mail engine and UI | `crates/romacs-mail`, `lisp/mail/` |
| Remote protocol, transports, cache, and UI | `crates/romacs-remote-proto`, `crates/romacs-remote`, `lisp/remote/` |
| Generic service registry and client | `lisp/session/romacs-service*.el` |

## Tests and governance

| Area | Location |
| --- | --- |
| Pinned GNU tests | `test/gnu/` |
| Romacs ERT, primitive, and integration tests | `test/romacs/` |
| Bundled package tests | `test/packages/` |
| Benchmark inputs | `test/bench/` |
| Test harness crates | `crates/romacs-infra`, `crates/romacs-gui-oracle`, `crates/romacs-test-fonts`, and test-build crates |
| Commands, support modules, and tool tests | `tools/` |
| Pins, censuses, and declared GNU divergences | `ledger/` |
| Packaging | `nix/`, `flake.nix` |
| Source documentation | `doc/` |

## Top-level structure

The full source tree also contains the Cargo workspace and lockfile, Rust toolchain pin, Cargo and nextest configuration, Nix flake, Make-based quality gates, GitHub automation, licensing, and architecture contracts. A new top-level entry must be recorded in the upstream architecture document because repository checks enforce that census.

## Documentation-branch structure

The independent `docs/windows` branch is intentionally much smaller:

```text
docs/
  .vitepress/config.mts
  architecture/
  porting/
  development/
  public/
  download.md
  index.md
.github/workflows/deploy.yml
package.json
package-lock.json
README.md
```

Do not merge the source tree into this branch merely to make source paths clickable. Link to the relevant source branch instead.

## Sources

- [Complete upstream repository map](https://github.com/romacs-org/romacs/blob/master/ARCHITECTURE.md)
- [Romacs source repository](https://github.com/romacs-org/romacs)
