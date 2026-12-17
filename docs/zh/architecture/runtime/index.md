# 运行时与 Lisp 机器

运行时是一台真正的 Emacs Lisp 机器，而不是附加在传统编辑器上的脚本接口。本章各页从语言职责逐步讲到状态所有权与执行。

```mermaid
flowchart LR
    Lisp[Emacs Lisp 策略] --> Reader[读取器与编译器]
    Reader --> Eval[求值器与原语]
    Eval --> GC[对象内存与 GC]
    Eval <--> Store[编辑器存储与核心]
    Eval --> Wait[执行轮与等待]
    Store --> Image[快照与工作虚拟机]
```

**阅读路径。**

1. [职责划分](/zh/architecture/runtime/responsibility-split)
2. [Rust 机器](/zh/architecture/runtime/rust-machine)
3. [Emacs Lisp](/zh/architecture/runtime/emacs-lisp)
4. [编辑器状态](/zh/architecture/runtime/editor-state)
5. [执行轮与等待](/zh/architecture/runtime/turns-and-waits)
6. [活动映像](/zh/architecture/runtime/live-images)
7. [工作虚拟机](/zh/architecture/runtime/worker-vms)
8. [兼容性与验证](/zh/architecture/runtime/compatibility)

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
