# Romacs 架构

Romacs 是一台以 Rust 编写、以 Emacs Lisp 编程的图形化 Lisp 机器。本指南从整体系统出发，逐步说明让各子系统保持独立的契约。

```mermaid
flowchart LR
    Input[宿主输入] --> Host[应用宿主]
    Host --> VM[主 Lisp 虚拟机]
    Lisp[GNU 与 Romacs Lisp] <--> VM
    VM <--> Store[带版本的编辑器状态]
    VM --> Snapshot[不可变帧快照]
    Snapshot --> Layout[纯布局]
    Layout --> Render[渲染线程与 GPU]
    VM <--> Services[可选外部服务]
```

**学习顺序。**

1. [系统分层](/zh/architecture/system-layers)介绍各组件及其职责。
2. [主要交互路径](/zh/architecture/interaction-path)跟随一次输入完成编辑与绘制。
3. [设计原则](/zh/architecture/design-principles)解释组件划分背后的规则。
4. [阅读指南](/zh/architecture/reading-guide)梳理各个深入章节。

**深入章节。**

- [运行时与 Lisp 机器](/zh/architecture/runtime/)——求值、语言、状态、等待、映像与隔离执行体。
- [显示与渲染](/zh/architecture/rendering/)——快照、布局、宿主、外部表面与背压。
- [并发与响应性](/zh/architecture/concurrency/)——顺序执行与并行执行中的所有权。
- [进程与服务边界](/zh/architecture/services/)——Rust、Lisp、C ABI 与外部进程之间的选择。
- [架构不变量](/zh/architecture/invariants/)——可执行的依赖与行为规则。
- [仓库地图](/zh/architecture/repository-map/)——每项主要契约对应的源码位置。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
