# 背景工作 VM

背景工作 VM 基於凍結輸入執行純函式、CPU 密集的 Elisp。它們透過訊息與所屬 VM 交換資料，而不共用可變 Lisp 物件。

```mermaid
sequenceDiagram
    participant M as 主 VM
    participant F as 凍結快照
    participant W as 背景工作 VM
    M->>F: 凍結輸入與版本
    F->>W: 開始純計算
    W->>W: 解析、搜尋或轉換
    W-->>M: 攜帶結果與版本的訊息
    M->>M: 拒絕過期結果，或在擁有者邊界應用
```

**適合的工作**包括解析、搜尋、同步，以及輸入可凍結、輸出為資料的轉換。

**不適合的工作**包括任意修改使用中的緩衝區或直接存取主機資源。這些操作應由所屬 VM 或外部服務執行。

**時效性規則。** 結果與輸入版本關聯。較新的編輯會使舊結果過期，而不允許背景計算覆蓋這些編輯。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
