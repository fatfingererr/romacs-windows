# 重播與重新連線

重新連線會根據持久化記錄檔狀態與新的連線世代重新建立連線，而不假定先前的用戶端狀態仍然有效。

```mermaid
sequenceDiagram
    participant E as 編輯器連線
    participant H as 持久主機
    participant J as 記錄檔
    E->>H: 使用 AI 代理身分建立連線
    H->>H: 驗證擁有者與端點世代
    H->>J: 讀取持久化工作階段序列
    J-->>H: 事件與檢查點
    H-->>E: 快照與有序重播
    E->>E: 協調 UI 並使舊控制代碼失效
    E->>H: 在連線世代中開始發出請求
```

**重播規則。** 事件有序且可識別，使重建不會重複使用者可見效果。

**狀態協調規則。** 舊連線控制代碼與進行中請求不會悄悄進入新世代。用戶端區分持久化工作階段狀態與臨時連線狀態。

---

<small>更多見：[服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
