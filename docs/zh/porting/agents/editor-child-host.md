# 编辑器子代理宿主

编辑器子进程形态把 `romacs-agent-host` 作为编辑器的子进程运行，并通过标准输入与输出交换有界记录。

```mermaid
flowchart LR
    Lisp[代理 Lisp UI] --> Editor[编辑器进程]
    Editor -->|stdin 与 stdout| Host[romacs-agent-host]
    Host --> Harness[代理测试框架]
    Host --> Journal[聊天与日志记录]
    Editor --> Ownership[编辑器子进程生命周期]
    Ownership --> Host
```

**保持的行为。** 聊天、批准、中断、停止、恢复、分叉、日志、重放与代理看板使用既定宿主协议。

**所有权。** 会话生命周期跟随编辑器。关闭编辑器不会神奇地把这种形态变成持久服务。

**协议。** 结构化记录与错误跨越 stdio；shell 包装器不重新定义代理策略。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
