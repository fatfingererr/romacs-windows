# 測試與治理

測試與治理位置負責保持可觀察行為，並執行架構約束。

| 領域 | 位置 |
| --- | --- |
| 固定的 GNU 測試 | `test/gnu/` |
| Romacs ERT、原始函式、整合測試 | `test/romacs/` |
| 隨附套件測試 | `test/packages/` |
| 基準測試輸入 | `test/bench/` |
| 測試框架 crate | `crates/romacs-infra`、`crates/romacs-gui-oracle`、`crates/romacs-test-fonts` |
| 命令、支援模組、工具測試 | `tools/` |
| 固定版本、清單、差異 | `ledger/` |
| 封裝 | `nix/`、`flake.nix` |
| 原始碼文件 | `doc/` |

**治理即程式碼。** 固定版本、派生檔案檢查、unsafe 宣告與異味 ratchet 讓架構審查可重複。契約變更應與測試和 ledger 更新一起提交，而不是隻有文字說明。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
