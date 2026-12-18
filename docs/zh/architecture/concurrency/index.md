# 并发与响应性

Romacs 保持 Lisp 可见语义顺序执行，同时允许独立工作在其他位置运行。正确机制取决于所有权，而不是对线程的普遍偏好。

<ArchifyDiagram name="architecture-concurrency-index" />

**阅读路径。**

1. [并发机制](/zh/architecture/concurrency/mechanisms)
2. [挂起机制](/zh/architecture/concurrency/parking)
3. [缓冲区权声明](/zh/architecture/concurrency/buffer-claims)
4. [工作线程隔离](/zh/architecture/concurrency/worker-isolation)
5. [进程与渲染执行](/zh/architecture/concurrency/process-render)
6. [并发设计检查](/zh/architecture/concurrency/design-checks)

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
