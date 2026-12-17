# 异步进程运行时

原生进程执行扩展现有 Romacs 运行时，而不是添加 Windows 专用启动器或事件循环。

**共享 Lisp 接口。** 进程创建、通道、过滤器、哨兵、退出状态、取消与标准 I/O 行为保持现有语义。

**原生机制。** Windows 句柄与 I/O 完成端口提供异步完成。注册表把它们转换为 Romacs 来源与等待事件。

```mermaid
flowchart LR
    Request[Lisp 进程请求] --> Shared[共享进程模型]
    Shared --> Native[原生进程适配器]
    Native --> IOCP[完成项注册表]
    IOCP --> Shared
    Shared --> Owner[所属虚拟机应用效果]
```

**排除项。** POSIX `fork` 或信号模拟、忙轮询、嵌套阻塞循环与第二异步运行时都不在设计内。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
