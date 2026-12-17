# 背景工作隔離

隔離把背景計算轉換為基於凍結資料的顯式請求與回應。

**輸入契約：**凍結快照、版本或身分，以及純計算。

**輸出契約：**包含結果及其推導來源身分的訊息。

```mermaid
flowchart LR
    Request[具版本的凍結請求] --> Worker[背景工作 VM]
    Worker --> Result[具版本的結果]
    Result --> Check{仍相符擁有者狀態？}
    Check -->|是| Apply[在循序邊界套用]
    Check -->|否| Discard[作為過期結果丟棄]
```

**沒有隱藏寫入。** 背景工作 VM 不能修改使用中的緩衝區或任意 Lisp 物件。主擁有者決定是否以及如何套用結果。

這個模型讓取消與過期結果行為顯式可見，而不是依靠時序碰運氣來保證正確性。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
