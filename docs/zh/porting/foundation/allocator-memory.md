# 分配器与内存策略

分配器选择与共享内存能力是显式架构属性，而不是不可见的构建替换。

**分配器契约。** Windows 构建通过修补后的 crate 与所需 retain 行为保留 jemalloc，不会悄悄替换为系统分配器。

**共享文件堆。** 基于共享文件堆的工作虚拟机启动需要映射、地址、所有权与恢复语义。这些语义构成独立能力契约；分配器的存在不能证明它们。

```mermaid
flowchart TD
    Allocator[jemalloc 策略] --> Objects[虚拟机对象分配]
    FileHeap[共享文件堆契约] --> Workers[工作虚拟机启动]
    FileHeap --> Images[映像映射要求]
    Objects -. 独立关注点 .-> FileHeap
```

**设计约束。** 固定地址与共享映射行为必须按其本义实现和测试。条件编译或不同分配器都不能替代这些能力。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
