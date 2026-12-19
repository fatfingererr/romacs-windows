# 架构阅读指南

各个深入章节回答不同的问题。按依赖顺序阅读，可以避免把某项机制当作孤立的技巧。

<ArchifyDiagram name="architecture-reading-guide" />

- 入门导读者可先读 [Romacs 的不可变帧](/zh/architecture/learning-from-emacs)与 [Romacs 的执行环境](/zh/architecture/execution-environment)。
- 从 [Rust 虚拟机](/zh/architecture/runtime/rust-machine)与 [Emacs Lisp](/zh/architecture/runtime/emacs-lisp)开始，理解职责划分。
- 继续阅读[执行轮与等待](/zh/architecture/runtime/turns-and-waits)及[缓冲区权声明](/zh/architecture/concurrency/buffer-claims)，理解执行语义。
- 跟随[帧处理管线](/zh/architecture/rendering/frame-pipeline)理解呈现过程。
- 添加原生或外部集成前，先阅读[边界选择](/zh/architecture/services/boundary-selection)。
- 修改系统时，最后使用[变更检查清单](/zh/architecture/invariants/change-checklist)。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
