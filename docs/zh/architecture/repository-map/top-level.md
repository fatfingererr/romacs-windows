# 顶层结构

顶层条目构成源码仓库的清单。添加条目是一项架构决策，因为检查会执行文档中定义的结构。

**主要条目：**`crates/`、`lisp/`、`etc/`、`assets/`、`test/`、`tools/`、`ledger/`、`doc/` 与 `nix/`。

**构建与工具链条目：**`Cargo.toml`、`Cargo.lock`、`.cargo/`、`.config/`、`rust-toolchain.toml`、`flake.nix`、`flake.lock` 与 `Makefile`。

**治理与法律条目：**`.github/`、`.dir-locals.el`、`.gitattributes`、`.gitignore`、`README.md`、`AGENTS.md`、`ARCHITECTURE.md`、`CONTRACT.md`、`COPYING` 与 `NOTICE`。

**规则。** 新顶层条目必须在架构文档中列名。这份清单防止新的所有权领域在仓库根部悄悄出现。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
