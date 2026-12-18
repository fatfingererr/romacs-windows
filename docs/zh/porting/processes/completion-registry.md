# 完成项注册表

进程级 I/O 完成端口注册表拥有原生注册，并把完成项转换为经过代次检查的 Romacs 事件。

<ArchifyDiagram name="porting-processes-completion-registry" />

**注册表职责**包括注册生命周期、完成路由、取消、EOF、过期来源拒绝与清理。

**单一注册表。** 进程与兼容的本地套接字共享同一完成模型，而不是引入各自独立的轮询循环。

---

<small>更多见：[共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
