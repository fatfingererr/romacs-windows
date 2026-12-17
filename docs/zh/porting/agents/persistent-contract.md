# 持久代理契约

持久代理的负责方独立于任何一个编辑器进程。持久化是一项生命周期契约，不只是进程尚未退出。

```mermaid
flowchart TD
    Agent[持久代理宿主] --> Owner[显式持久负责方]
    Agent --> Lock[所有权与存活记录]
    Agent --> Endpoint[私有控制端点]
    Agent --> Journal[持久日志]
    EditorA[编辑器挂接 A] --> Endpoint
    EditorB[编辑器挂接 B] --> Endpoint
    Endpoint --> Epoch[宿主与挂接代次]
```

**必需能力。** 隐藏控制台运行、所有权验证、存活、独立停止、有界端点路径、重放、重新挂接与过期句柄拒绝。

**实现区别。** 固定 Windows 基线记录编辑器子进程 stdio。本页规定持久形态所需的额外契约，不把该基线重新标记为持久。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
