# 代理生命周期与安全

代理生命周期与安全是同一项契约：端点隐私、所有者身份、有界记录与代次安全清理相互依赖。

- 使用一个原生进程与完成项注册表。
- 显式声明编辑器子进程或持久所有权。
- 要求同用户端点与路由文件验证。
- 保持有界记录与结构化错误。
- 让聊天、批准、日志、重放与委托语义可观察。
- 定义清理、重连、代次与过期结果行为。
- 拒绝停止、挂接、重放或进程创建的虚假成功。
- 把 POSIX 兼容层与未经身份验证的替代传输排除在设计之外。

```mermaid
flowchart LR
    Identity[所有者身份] --> Endpoint[私有端点]
    Endpoint --> Protocol[有界协议]
    Protocol --> Epoch[连接代次]
    Epoch --> Lifecycle[停止、清理与重放]
    Lifecycle --> Identity
```

**基线参考。** 不可变能力矩阵把已记录的 Windows 实现与本章的额外设计契约分开。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
