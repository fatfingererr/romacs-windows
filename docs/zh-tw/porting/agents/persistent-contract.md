# 持久 AI 代理契約

持久 AI 代理的擁有者獨立於任何一個編輯器處理程序。持久化是一項生命週期契約，不只是處理程序尚未結束。

```mermaid
flowchart TD
    Agent[持久 AI 代理主機] --> Owner[明確的持久擁有者]
    Agent --> Lock[所有權與存活記錄]
    Agent --> Endpoint[私有控制端點]
    Agent --> Journal[持久記錄檔]
    EditorA[編輯器連線 A] --> Endpoint
    EditorB[編輯器連線 B] --> Endpoint
    Endpoint --> Epoch[主機與連線世代]
```

**必需能力。** 隱藏控制檯執行、所有權驗證、存活、獨立停止、有上限的端點路徑、重播、重新連線與拒絕過期控制代碼。

**實作區別。** 固定版本的 Windows 基線記錄編輯器子處理程序 stdio。本頁規定持久形式所需的額外契約，不會把該基線重新標記為持久化。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
