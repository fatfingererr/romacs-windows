# 所有權不變條件

每個可變資源都有擁有者，每個跨界效果都有明確的套用位置。

- Lisp 可見的變更在循序邊界發生於狀態擁有者。
- 修改緩衝區需要對應的寫入宣告。
- 算繪消費不可變快照，不修改編輯器狀態。
- 背景工作 VM 接收凍結輸入並回傳訊息。
- 外部服務擁有自己的執行階段，絕不存取 VM 記憶體或 Lisp 物件。
- 非同步請求必須定義取消、逾時、過期結果與失敗行為。

```mermaid
flowchart LR
    Mutation[請求的效果] --> Owner{正確的擁有者？}
    Owner -->|否| Reject[拒絕或改道]
    Owner -->|是| Claim[取得所需宣告或身分]
    Claim --> Boundary[在乾淨邊界應用]
    Boundary --> Publish[發行不可變結果]
```

**沒有隱藏擁有者。** 算繪器、背景工作 VM 或服務不會僅因直接存取更方便，就成為編輯器狀態的擁有者。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
