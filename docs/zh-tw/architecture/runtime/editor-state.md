# 編輯器狀態

編輯器狀態被刻意設計為可與求值分離。`romacs-store` 負責具版本的文字及相關後設資料，`romacs-core` 負責執行回合、等待、宣告與純編輯器型別。

| 狀態 | 擁有者 | 依賴求值器 |
| --- | --- | --- |
| 具版本文字與交易 | `romacs-store` | 否 |
| 標記、屬性、覆蓋層、復原 | `romacs-store` | 否 |
| 執行回合、等待、緩衝區寫入宣告 | `romacs-core` | 否 |
| Lisp 可見的緩衝區與命令 | `romacs-vm` | 是 |

**分離為何重要。**

- 無需執行 Lisp 即可測試儲存行為。
- 狀態變更規則與字型和算繪保持獨立。
- 凍結輸入可以跨越快照與背景工作 VM 邊界，而無需共用任意 VM 物件。

```mermaid
flowchart LR
    Command[Lisp 命令] --> Claim[緩衝區寫入宣告]
    Claim --> Transaction[儲存交易]
    Transaction --> Version[新編輯器版本]
    Version --> Snapshot[歸接收方所有的顯示或工作輸入]
```

命令透過宣告與交易路徑修改文字；呈現層觀察由此產生的版本，而不是命令的臨時工作狀態。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
