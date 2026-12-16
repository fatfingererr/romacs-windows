# Top-level Structure

Top-level entries form a census of the source repository. Adding one is an architectural decision because checks enforce the documented structure.

**Primary entries:** `crates/`, `lisp/`, `etc/`, `assets/`, `test/`, `tools/`, `ledger/`, `doc/`, and `nix/`.

**Build and toolchain entries:** `Cargo.toml`, `Cargo.lock`, `.cargo/`, `.config/`, `rust-toolchain.toml`, `flake.nix`, `flake.lock`, and the `Makefile`.

**Governance and legal entries:** `.github/`, `.dir-locals.el`, `.gitattributes`, `.gitignore`, `README.md`, `AGENTS.md`, `ARCHITECTURE.md`, `CONTRACT.md`, `COPYING`, and `NOTICE`.

**Rule.** A new top-level entry must be named in the architecture document. The census prevents new ownership domains from appearing unnoticed at the repository root.

---

**Immutable source references:** [Romacs architecture at d82d94c3](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md).
