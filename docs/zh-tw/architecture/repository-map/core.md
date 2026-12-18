# 核心應用程式與編輯器

這些位置實作應用程式主機、Romacs 虛擬機器、具版本編輯器狀態、快照、配置器與 Lisp 執行階段。

| 領域 | 位置 |
| --- | --- |
| GUI、批次模式、啟動、世界映像、計時器、繪製迴圈 | `crates/romacs-vm-gui` |
| 虛擬機器、讀取器、求值器、編譯器、GC、原始函式、緩衝區、命令 | `crates/romacs-vm` |
| 具版本文字、屬性、標記、覆蓋層、復原、交易 | `crates/romacs-store` |
| 執行回合、等待、宣告、純編輯器模組 | `crates/romacs-core` |
| 根參照型別 | `crates/romacs-brand` |
| 快照型別與派生支援 | `crates/romacs-snapshot`、`crates/romacs-snapshot-derive` |
| 配置器 | `crates/romacs-allocator` |
| GNU 與 Romacs Lisp | `lisp/` |
| 執行階段資料 | `etc/` |

**導覽規則。** 從這裡標出的擁有者開始，再跟隨其輸入與輸出契約。不要僅因主機或虛擬機器二進位檔是方便入口，就在主機實作儲存行為，或在虛擬機器實作顯示策略。

---

<small>更多見：[核心 crate](https://github.com/romacs-org/romacs/tree/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates) `d82d94c3` · [Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
