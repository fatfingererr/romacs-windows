# Romacs 的不可变帧

**不可变帧**是在某个时刻取得的稳定显示结果。可以把它想成编辑器的一张**照片**：缓冲区之后仍可继续变化，但正在布局或绘制的这张照片不会在渲染器脚下被改掉。

实现把边界上的值称为 `FrameSnapshot`。“不可变帧”强调显示结果，“不可变快照”强调有版本的数据。不可变的是交付出去的这个版本，**不是**编辑器继续编辑的能力。

本文先说明快照是什么、Romacs 为什么需要它，再分析优点与代价，最后对照 GNU Emacs 的不同做法。

## 1. 不可变帧位于哪里？

`romacs-store` 管理可变、有版本的编辑器状态：缓冲区文本、markers、文本属性、overlays、撤销信息与事务。主虚拟机和 Emacs Lisp 命令修改这些状态。显示准备完成后，Romacs 把一份稳定结果交给呈现层：

```text
romacs-store 中可变的编辑器状态
   ↓
主虚拟机：命令与 Emacs Lisp 显示准备
   ↓
不可变 FrameSnapshot
   ↓
纯 Rust 布局
   ↓
场景
   ↓
渲染线程／GPU
```

边界只有一个方向：

- 编辑侧可以继续产生新状态。
- 呈现侧读取自己拿到的版本。
- 布局与渲染不能在绘制时修改缓冲区或回调 Lisp。

所以，“不可变”不是说画面永远冻结，而是说**一个帧内部保持稳定；更新的状态会产生新的快照**。

参见 [`frame.rs`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm/src/display/frame.rs)、[编辑器状态](/zh/architecture/runtime/editor-state)与[帧处理管线](/zh/architecture/rendering/frame-pipeline)。

## 2. Romacs 为什么需要这条边界？

需求不只是“让绘制更快”，而是让编辑、可编程显示准备与呈现通过明确的所有权边界合作。

### 并发变化时仍看到一致画面

旧帧可能还在布局或渲染线程上，命令已经产生了新文本。如果双方共享可变状态，渲染器可能读到一半旧、一半新的内容。避免这种情况需要单线程顺序、锁或细粒度版本检查。

快照则让每个消费者看到一个完整、一致的版本。如果它已经过期，Romacs 可以直接丢弃，而不必在绘制到一半时修补它。

### 呈现不依赖活动的 Lisp 世界

Emacs Lisp 仍负责命令、模式与显示相关策略；但快照交付后，渲染器不必遍历活动的 Lisp 对象、求值 mode line 表达式，或向主模式询问 face。

这让渲染侧更容易调度与推理。缓慢的绘制只会延迟呈现，不会重写编辑历史，也不要求渲染器与任意 Lisp 执行同步。

### 明确处理过期结果与背压

有版本的交付让“这个结果已经旧了”成为可表达的状态。当较早的显示工作尚未完成、新输入又到达时，系统可以丢弃过期工作，而不是让过期帧无限排队。

Agent 驱动的编辑也会受益：后台或自动命令产生新状态时，旧帧可能仍在呈现。不过，快照并不是 Agent 专用机制；普通输入、窗口变化与渲染同样使用这条边界。

### 为渲染管线提供稳定输入

GPU 绘制会受益于稳定、准备好的输入，但 **GPU 不是不可变帧存在的根本原因**。可变渲染器也能使用 GPU。Romacs 主要通过快照定义所有权、一致性与并发规则。

同样，Lisp 虚拟机并不强制采用这种设计。Lisp 虚拟机可以搭配许多显示架构；Romacs 选择它，是为了把呈现与活动的 Lisp 机器分开。

## 3. 快照变成不可变之前发生什么？

Romacs 没有移除可编程 redisplay，而是在纯呈现边界**之前**完成依赖 Lisp 的准备：

```text
frame_snapshot
   ↓
prepare_redisplay
   ├─ pre-redisplay-functions
   └─ window-change hooks
   ↓
逐个窗口处理
   ├─ 可选的提前 fontify
   ├─ 调整 point 可见性
   ├─ window-start 改变时执行 window-scroll-functions
   ├─ fontify 可见范围
   └─ 展开 mode line／header line 的 :eval
   ↓
不可变 FrameSnapshot
   ↓
纯 Rust 布局 → 场景 → 渲染线程／GPU
```

图中所有 Lisp 求值都在主虚拟机生成快照之前或之中执行，不在渲染线程或 GPU 上执行。

### 字体化

Rust 找出仍需字体化的可见范围，再调用 Lisp，并防止递归 redisplay 与递归字体化。Lisp 修改文本属性后，Rust 会重新读取状态并进行有界重试，而不是假定一次调用必定成功。

处理大文件时，工作虚拟机可以在编辑器空闲时字体化缓冲区快照，分批传回文本属性。主虚拟机应用有效结果、丢弃过期结果；如果范围尚未完成，它可以自行完成，而不是等待工作虚拟机。

在经典 C 模式中，小幅 `self-insert-command` 编辑可能先以继承的 face 显示插入字符，下一帧再字体化。这项有意的差异记录在 [`VM2-CC-FONTIFY-AFTER-FRAME.md`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ledger/divergences/VM2-CC-FONTIFY-AFTER-FRAME.md)。

### Mode line 与窗口 Hook

固定 `%` mode line 格式由 Rust 处理。`:eval` 项目仍会通过 [`mode_line.rs`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm/src/mode_line.rs) 调用 Lisp 求值器，但它属于显示准备，不是 GPU 渲染器的回调。

Rust 会先检查相关状态，再决定是否因窗口大小变化进入 Lisp。滚动时，它检测 `window-start` 的变化，调用 Hook，然后重新读取窗口状态，因为 Lisp 可能再次修改它。参见 [`redisplay.rs`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm/src/display/redisplay.rs) 与 [`window_change.rs`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm/src/window_change.rs)。

三种执行角色因此必须区分：

| 角色 | 职责 |
| --- | --- |
| 主虚拟机 | 持有权威编辑器状态，执行命令与 redisplay 相关 Lisp。 |
| 工作虚拟机 | 从缓冲区快照计算隔离工作，例如字体化。 |
| 渲染线程／GPU | 消费布局与场景数据，不求值 Lisp，也不修改缓冲区。 |

## 4. 优点与代价

| 优点 | 代价与限制 |
| --- | --- |
| 每个消费者都看到一个一致的显示版本。 | 必须准备并传递显示数据。 |
| 所有权明确，渲染没有反向修改缓冲区的路径。 | 旧帧在消费者释放前可能继续占用内存。 |
| 工作可以跨线程，不必回调活动的 Lisp 机器。 | 为过期帧做的工作可能浪费。 |
| 可以识别并丢弃过期帧。 | 可见帧可能暂时落后于最新编辑状态。 |
| 缓慢呈现不需要与任意 Lisp 同步。 | 快照准备期间的慢 Lisp 仍会延迟新帧。 |

最后一项很重要：**不可变帧不会消除慢 mode line Lisp 或所有字体化延迟。** 它把这些成本与纯布局、渲染分开，并不会让所有显示准备免费。

持久化或有版本的数据结构可能降低复制成本，但那是另一项实现选择。这项设计既不要求、也不能证明 Romacs 使用 rope。

性能结果也不能只归因于不可变帧。响应能力取决于有界工作、版本检查、工作虚拟机隔离、调度、渲染与其他实现决策；分析 benchmark 前必须先做性能剖析。

## 5. GNU Emacs 有何不同？

GNU Emacs 的 **redisplay** 决定哪些文本、窗口位置、face、mode line 与其他元素应该显示。在此过程中，它可以直接调用 Lisp：

| Redisplay 情况 | Lisp 入口 |
| --- | --- |
| 可见文本尚未 fontify | `fontification-functions`，通常进入 JIT Lock、Font Lock 与主模式 |
| Mode line 项目包含 `:eval` | 该项目中的任意 Lisp |
| 窗口滚动或改变大小 | 相关的 window-scroll 或 window-change Hook |

这些都是条件式入口，不是每一帧都会执行的调用清单。

### GNU 做法的优点

**JIT Font Lock 避免不必要的工作。** 打开大文件时先字体化整个文件可能很昂贵，所以 GNU 可以只按需处理可见部分；参见 [Font Lock 手册](https://www.gnu.org/software/emacs/manual/html_node/emacs/Font-Lock.html)。

**显示时求值能得到新鲜结果，也极具扩展性。** Mode line 的 `:eval` 表达式可能读取 point、当前缓冲区、窗口或 frame、narrowing、进程、版本控制状态，以及 Lisp 能访问的任何其他状态。在当前上下文中求值，不需要一套通用依赖系统预测任意用户自定义计算；参见 [Mode Line Data](https://www.gnu.org/software/emacs/manual/html_node/elisp/Mode-Line-Data.html)。

### 相应的取舍

同一设计也让显示决策与活动的 Lisp 机器紧密耦合。慢 Lisp 会直接拖延 redisplay；求值代码可能修改显示代码正在使用的全局状态；独立渲染线程也无法随意回调唯一的 Lisp 机器。

所以，核心差异不是“Emacs 的像素可变，Romacs 的像素不可变”，而是 **Lisp 执行与活动编辑器状态位于呈现流程的哪个位置**：

| 问题 | Romacs | GNU Emacs |
| --- | --- | --- |
| 显示相关 Lisp 何时执行？ | 快照准备之前或之中 | Redisplay 决策期间 |
| 什么进入纯布局与渲染？ | 不可变 `FrameSnapshot` | 没有对应的 Romacs 式所有权边界 |
| Romacs 渲染线程会求值 Lisp 吗？ | 不会 | 不适用；GNU 显示代码与 Lisp 机器紧密耦合 |
| 得到什么？ | 稳定交付与独立呈现 | 按需计算、新鲜结果与直接扩展能力 |
| 主要代价是什么？ | 快照准备与明确的新鲜度管理 | 同步延迟与共享状态耦合 |

Romacs 保留 Lisp 显示准备。它改变的是准备完成后的边界，不是把 Lisp 从编辑或显示策略中移除。

## 6. 为什么 GNU Emacs 不能只把绘制移到另一条线程？

只移动最后绘制操作，redisplay 对 Lisp 的调用与对 Lisp 对象的使用仍然留在原处。

在 [2025 年 emacs-devel 讨论](https://lists.gnu.org/r/emacs-devel/2025-08/msg00209.html)中，Gerd Möllmann 提到自己在 redisplay 回调 Lisp 之处停下，Eli Zaretskii 则把显示代码与 Lisp 机器、Lisp 对象的关系描述为紧密耦合。相关的[并发 redisplay 讨论](https://lists.gnu.org/archive/html/emacs-devel/2025-08/msg00240.html)考虑过先准备有版本的文本与显示信息，再交给 GUI 代码。Eli 也提醒，如果 `redisplay_windows` 仍等待主 Lisp 命令，只移动最后绘制步骤的收益可能有限。

兼容性是另一项成本。Eli 在 [2023 年的讨论](https://lists.gnu.org/archive/html/emacs-devel/2023-07/msg00400.html)中谈到 redisplay Hook 与 mode line `:eval` 引起的全局状态错误，包括求值期间选中的窗口或 frame 被删除。[慢 mode line 讨论](https://lists.gnu.org/archive/html/emacs-devel/2023-09/msg01190.html)考虑过对 `:eval` 做 debounce，在减少昂贵求值与可能显示过期信息之间取舍。

因此，GNU 若要采用 Romacs 式边界，必须保留或有意重新定义可编程 redisplay 语义，而不只是增加一条线程。

## 7. 简短总结

> Romacs 在纯布局与渲染之前准备稳定、有版本的快照。就像照片一样，即使编辑器产生了新状态，这个帧也不会改变。它让呈现得到一致输入，并移除渲染器对 Lisp 的回调；代价是快照准备、可能浪费的过期工作，以及新鲜度管理。GNU Emacs 则允许 redisplay 直接调用 Lisp，以紧密耦合换取新鲜结果与灵活性。

## 8. 检查是否理解

1. 为什么不可变帧不会阻止后续编辑？
2. `FrameSnapshot` 边界改变了什么所有权？
3. 为什么过期快照可以丢弃，而不必修补？
4. 哪些 Lisp 回调仍会在 Romacs 完成快照前执行？
5. 呈现与 Lisp 分开后，仍有哪些成本？
6. 为什么 GNU Emacs 在 redisplay 时执行字体化与 mode line 代码？
7. 为什么只把 GNU 最后的绘制调用移到另一条线程还不够？

### 继续阅读

- [主要交互路径](/zh/architecture/interaction-path)
- [Romacs 的执行环境](/zh/architecture/execution-environment)
- [帧处理管线](/zh/architecture/rendering/frame-pipeline)
- [工作线程隔离](/zh/architecture/concurrency/worker-isolation)
- [`VM2-REDISPLAY2.md`](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ledger/divergences/VM2-REDISPLAY2.md)：已记录的 redisplay 差异
