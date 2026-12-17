# 架构阅读指南

各个深入章节回答不同的问题。按依赖顺序阅读，可以避免把某项机制当作孤立的技巧。

```mermaid
flowchart TD
    A[运行时：谁拥有状态？] --> B[并发：工作何时能在别处运行？]
    A --> C[显示：状态如何变成像素？]
    B --> D[服务：工作何时应离开进程？]
    C --> E[不变量：哪些依赖被禁止？]
    D --> E
    E --> F[仓库地图：契约在哪里实现？]
```

- 从 [Rust 机器](/zh/architecture/runtime/rust-machine)与 [Emacs Lisp](/zh/architecture/runtime/emacs-lisp)开始，理解职责划分。
- 继续阅读[执行轮与等待](/zh/architecture/runtime/turns-and-waits)及[缓冲区权声明](/zh/architecture/concurrency/buffer-claims)，理解执行语义。
- 跟随[帧处理管线](/zh/architecture/rendering/frame-pipeline)理解呈现过程。
- 添加原生或外部集成前，先阅读[边界选择](/zh/architecture/services/boundary-selection)。
- 修改系统时，最后使用[变更检查清单](/zh/architecture/invariants/change-checklist)。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
