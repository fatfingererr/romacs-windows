# 核心应用与编辑器

这些位置实现应用宿主、Romacs 虚拟机、带版本编辑器状态、快照、分配器与 Lisp 运行时。

| 领域 | 位置 |
| --- | --- |
| GUI、批量模式、启动、世界映像、定时器、绘制循环 | `crates/romacs-vm-gui` |
| 虚拟机、读取器、求值器、编译器、GC、原语、缓冲区、命令 | `crates/romacs-vm` |
| 带版本文本、属性、标记、覆盖层、撤销、事务 | `crates/romacs-store` |
| 执行轮、等待、权声明、纯编辑器模块 | `crates/romacs-core` |
| 根引用类型 | `crates/romacs-brand` |
| 快照类型与派生支持 | `crates/romacs-snapshot`、`crates/romacs-snapshot-derive` |
| 分配器 | `crates/romacs-allocator` |
| GNU 与 Romacs Lisp | `lisp/` |
| 运行时数据 | `etc/` |

**导航规则。** 从这里标出的负责方开始，再跟随其输入与输出契约。不要仅因宿主或虚拟机二进制是方便入口，就在宿主实现存储行为，或在虚拟机实现显示策略。

---

<small>更多见：[核心 crate](https://github.com/romacs-org/romacs/tree/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates) `d82d94c3` · [Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
