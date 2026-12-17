# MCP 中繼與委派

MCP 中繼與委派結合本機連線，以及明確的 worktree、工作階段與世代所有權。

```mermaid
sequenceDiagram
    participant H as AI 代理執行框架
    participant R as MCP 中繼
    participant M as Romacs 機器
    participant D as 被委派的 worktree 工作階段
    H->>R: 有上限的 MCP 請求
    R->>M: 工具或編輯器請求
    M-->>R: 結構化結果或錯誤
    R-->>H: MCP 回應
    H->>R: 委派請求
    R->>D: 建立或連線至自有工作階段
    D-->>H: 具版本的委派結果
```

**重新連線規則。** 新中繼連線協商新世代，並使舊控制代碼失效。自動重新連線不表示狀態會自動延續。

**委派規則。** Worktree 與 AI 代理執行框架的所有權都必須明確；只有當結果身分仍與提出請求的工作階段相符時，才會套用委派結果。

---

<small>更多見：[服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
