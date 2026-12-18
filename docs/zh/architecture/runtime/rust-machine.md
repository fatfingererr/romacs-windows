# Rust 虚拟机

`romacs_vm::Vm` 类型表示一个 Romacs 虚拟机。Rust 实现那些正确性依赖原生所有权、内存布局或可预测底层行为的设施。

<ArchifyDiagram name="architecture-runtime-rust-machine" />

**原生设施包括：**读取与求值、加载、对象根引用、正则表达式、JSON、tree-sitter、语法摘要、进程监督以及显示宿主集成。

**边界规则。** 原生加速并不要求每项底层操作都经由 Lisp。反过来，原生代码也不会把用户策略隐藏为固定的应用行为；命令与模式仍是 Lisp 程序。

**源码定位。** 运行时地图将 `crates/romacs-vm` 标为负责方，并把 `romacs-store`、`romacs-core` 等纯组件与求值分开。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [romacs-vm](https://github.com/romacs-org/romacs/tree/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm) `d82d94c3`</small>
