# 运行时能力边界

虚拟机求值、共享内存、工作虚拟机启动与活动映像是独立能力层。一层的证据不能证明其他层。

```mermaid
flowchart TD
    VM[原生虚拟机求值] --> Lisp[Core Lisp 行为]
    VM --> Host[原生宿主能力]
    Heap[共享文件堆语义] --> Isolate[工作虚拟机启动]
    Mapping[固定地址映射语义] --> Image[活动映像]
    Lisp -. 不蕴含 .-> Isolate
    Lisp -. 不蕴含 .-> Image
```

**共享文件堆**需要映射、所有权、冻结输入与恢复行为。**活动映像**还需要地址与原子恢复契约。

**源码加载路径。** 启动时从源码加载 Lisp 本身就是完整执行路径，但不是快照恢复的证据。

**静态基线。** 能力矩阵记录固定 Windows 树中存在哪些能力层。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
