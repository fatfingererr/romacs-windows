# 测试与治理

测试与治理位置负责保持可观察行为，并执行架构约束。

| 领域 | 位置 |
| --- | --- |
| 固定的 GNU 测试 | `test/gnu/` |
| Romacs ERT、原语、集成测试 | `test/romacs/` |
| 随附软件包测试 | `test/packages/` |
| 基准测试输入 | `test/bench/` |
| 测试框架 crate | `crates/romacs-infra`、`crates/romacs-gui-oracle`、`crates/romacs-test-fonts` |
| 命令、支持模块、工具测试 | `tools/` |
| 固定版本、清单、差异 | `ledger/` |
| 打包 | `nix/`、`flake.nix` |
| 源码文档 | `doc/` |

**治理即代码。** 固定版本、派生文件检查、unsafe 声明与异味 ratchet 让架构审查可重复。契约变更应与测试和 ledger 更新一起提交，而不是只有文字说明。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
