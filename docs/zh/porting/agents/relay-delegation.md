# MCP 中继与委托

MCP 中继与委托把本地连接和显式 worktree、会话及代次所有权组合起来。

<ArchifyDiagram name="porting-agents-relay-delegation" />

**重连规则。** 新中继连接协商新代次，并使旧句柄失效。自动重连不表示状态自动连续。

**委托规则。** Worktree 与测试框架所有权保持显式；只有身份仍匹配请求会话时，才应用委托结果。

---

<small>更多见：[服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
