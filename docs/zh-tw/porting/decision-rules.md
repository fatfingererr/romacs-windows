# 原生決策規則

每項平台調整都可以這樣評估：從共用契約追蹤到原生機制，再追蹤回可觀察行為。

```mermaid
flowchart LR
    Contract[共用 Romacs 契約] --> Mechanism{原生機制能保持契約？}
    Mechanism -->|是| Implement[在現有邊界後實作]
    Mechanism -->|否| Optional{能力可以保持選用？}
    Optional -->|是| Absent[報告可處理的缺失]
    Optional -->|否| ContractChange[顯式契約級設計審查]
    Implement --> Verify[行為與失敗證據]
    Absent --> Verify
```

**可接受結果。** 實作等價語意；如實回報選用能力缺失；或有意修改共用契約。

**不可接受結果。** 悄悄削弱語意、隱藏模擬、為方便而引入並行執行階段，或未產生請求效果卻報告成功。

**證據規則。** 測試包括正向行為，以及拒絕、取消、清理、安全與復原。僅有編譯結果不能證明語意正確。

---

<small>更多見：[共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d` · [服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
