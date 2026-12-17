# 完成项注册表

进程级 I/O 完成端口注册表拥有原生注册，并把完成项转换为经过代次检查的 Romacs 事件。

```mermaid
sequenceDiagram
    participant R as 进程运行时
    participant C as IOCP 注册表
    participant H as 原生句柄
    participant V as 主虚拟机
    R->>C: 以来源代次注册句柄
    C->>H: 关联原生完成项
    H-->>C: 字节、EOF 或错误
    C->>C: 验证来源与代次
    C-->>V: 通道、过滤器或哨兵事件
    V->>V: 在所有者边界应用可见效果
```

**注册表职责**包括注册生命周期、完成路由、取消、EOF、过期来源拒绝与清理。

**单一注册表。** 进程与兼容的本地套接字共享同一完成模型，而不是引入各自独立的轮询循环。

---

<small>更多见：[共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
