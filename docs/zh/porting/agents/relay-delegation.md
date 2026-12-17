# MCP 中继与委托

MCP 中继与委托把本地连接和显式 worktree、会话及代次所有权组合起来。

```mermaid
sequenceDiagram
    participant H as 代理测试框架
    participant R as MCP 中继
    participant M as Romacs 机器
    participant D as 被委托的 worktree 会话
    H->>R: 有界 MCP 请求
    R->>M: 工具或编辑器请求
    M-->>R: 结构化结果或错误
    R-->>H: MCP 响应
    H->>R: 委托请求
    R->>D: 创建或挂接自有会话
    D-->>H: 带版本的委托结果
```

**重连规则。** 新中继连接协商新代次，并使旧句柄失效。自动重连不表示状态自动连续。

**委托规则。** Worktree 与测试框架所有权保持显式；只有身份仍匹配请求会话时，才应用委托结果。

---

<small>更多见：[服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
