# Rust 机器

`romacs_vm::Vm` 类型表示一台 Lisp 机器。Rust 实现那些正确性依赖原生所有权、内存布局或可预测底层行为的设施。

```mermaid
flowchart TD
    Vm[romacs_vm::Vm] --> Objects[对象内存与 GC]
    Vm --> Read[读取器]
    Vm --> Eval[求值器与编译器]
    Vm --> Prim[原语]
    Vm --> Buffers[缓冲区与文本]
    Vm --> Proc[进程与定时器]
    Vm --> Syntax[语法基础设施]
```

**原生设施包括：**读取与求值、加载、对象根引用、正则表达式、JSON、tree-sitter、语法摘要、进程监督以及显示宿主集成。

**边界规则。** 原生加速并不要求每项底层操作都经由 Lisp。反过来，原生代码也不会把用户策略隐藏为固定的应用行为；命令与模式仍是 Lisp 程序。

**源码定位。** 运行时地图将 `crates/romacs-vm` 标为负责方，并把 `romacs-store`、`romacs-core` 等纯组件与求值分开。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [romacs-vm](https://github.com/romacs-org/romacs/tree/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm) `d82d94c3`</small>
