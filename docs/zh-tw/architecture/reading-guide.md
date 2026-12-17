# 架構閱讀指南

各個深入章節回答不同的問題。依照相依性順序閱讀，可以避免把某項機制當作孤立的技巧。

```mermaid
flowchart TD
    A[執行階段：誰擁有狀態？] --> B[並行：工作何時能在別處執行？]
    A --> C[顯示：狀態如何變成畫素？]
    B --> D[服務：工作何時應離開處理程序？]
    C --> E[不變條件：禁止哪些相依性？]
    D --> E
    E --> F[儲存庫地圖：契約在哪裡實作？]
```

- 從 [Rust 機器](/zh-tw/architecture/runtime/rust-machine)與 [Emacs Lisp](/zh-tw/architecture/runtime/emacs-lisp)開始，理解職責劃分。
- 繼續閱讀[執行回合與等待](/zh-tw/architecture/runtime/turns-and-waits)及[緩衝區寫入宣告](/zh-tw/architecture/concurrency/buffer-claims)，理解執行語意。
- 跟隨[影格處理管線](/zh-tw/architecture/rendering/frame-pipeline)理解呈現過程。
- 新增原生或外部整合前，先閱讀[邊界選擇](/zh-tw/architecture/services/boundary-selection)。
- 修改系統時，最後使用[變更檢查清單](/zh-tw/architecture/invariants/change-checklist)。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
