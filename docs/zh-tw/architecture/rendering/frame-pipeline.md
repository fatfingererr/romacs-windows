# 影格處理管線

不可變快照是編輯器執行與呈現之間的同步點。算繪工作絕不遍歷使用中的 Lisp 物件。

```mermaid
sequenceDiagram
    participant V as 主 VM
    participant P as 顯示協定
    participant L as 版面配置
    participant D as 顯示執行階段
    participant G as GPU 算繪器
    V->>P: 在執行回合邊界發行不可變影格
    P->>L: 由版面配置擁有的輸入
    L->>D: 已定位場景與繪製資料
    D->>G: 在算繪執行緒提交
    G-->>D: 已呈現表面
    Note over V,G: 算繪階段不修改緩衝區
```

**VM 的職責**止於產生結構良好的顯示資料。**版面配置的職責**是以純函式將其轉換為已定位內容。**顯示執行階段的職責**是執行緒與表面所有權。**算繪器的職責**是 GPU 繪製。

這條管線允許丟棄過期或被取代的影格，而不影響編輯器正確性。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
