# Emacs Lisp 运行时与 Lisp 机器模拟器

Emacs Lisp 运行时是真正的 Emacs Lisp 机器模拟器的核心，而不是附加在传统编辑器上的脚本接口。本章各页从语言职责逐步讲到状态所有权与执行。

<ArchifyDiagram name="architecture-runtime-index" />

**阅读路径。**

1. [职责划分](/zh/architecture/runtime/responsibility-split)
2. [Rust 虚拟机](/zh/architecture/runtime/rust-machine)
3. [Emacs Lisp](/zh/architecture/runtime/emacs-lisp)
4. [编辑器状态](/zh/architecture/runtime/editor-state)
5. [执行轮与等待](/zh/architecture/runtime/turns-and-waits)
6. [活动映像](/zh/architecture/runtime/live-images)
7. [工作虚拟机](/zh/architecture/runtime/worker-vms)
8. [兼容性与验证](/zh/architecture/runtime/compatibility)

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
