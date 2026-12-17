# 窗口与 GPU 宿主

`winit` 提供原生窗口与事件流，Vulkan 上的 `wgpu` 通过显示运行时呈现不可变场景。

```mermaid
sequenceDiagram
    participant W as winit 事件流
    participant H as 宿主
    participant V as 主虚拟机
    participant D as 显示运行时
    participant G as Vulkan 表面
    W->>H: 原生输入事件
    H->>V: 共享命令或编辑器操作
    V->>D: 不可变帧快照
    D->>G: 在渲染线程绘制
    G-->>W: 呈现到原生窗口
```

**线程边界。** 渲染线程不访问活动 Lisp 对象，也不修改缓冲区。窗口系统与 GPU 错误由宿主和显示运行时处理。

**表面恢复。** 表面或设备恢复后，根据有效快照重建呈现；编辑器状态仍是权威来源。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
