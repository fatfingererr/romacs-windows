# 最上層結構

最上層條目構成原始碼儲存庫的清單。新增條目是一項架構決策，因為檢查會執行文件中定義的結構。

**主要條目：**`crates/`、`lisp/`、`etc/`、`assets/`、`test/`、`tools/`、`ledger/`、`doc/` 與 `nix/`。

**建置與工具鏈條目：**`Cargo.toml`、`Cargo.lock`、`.cargo/`、`.config/`、`rust-toolchain.toml`、`flake.nix`、`flake.lock` 與 `Makefile`。

**治理與法律條目：**`.github/`、`.dir-locals.el`、`.gitattributes`、`.gitignore`、`README.md`、`AGENTS.md`、`ARCHITECTURE.md`、`CONTRACT.md`、`COPYING` 與 `NOTICE`。

**規則。** 新最上層條目必須在架構文件中列名。這份清單防止新的所有權領域在儲存庫根部悄悄出現。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
