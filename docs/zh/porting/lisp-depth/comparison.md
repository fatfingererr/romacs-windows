# 三种引擎对比

GNU Emacs、Neomacs 与 Romacs 以三种不同架构回答“Lisp 可以嵌套多深”。本页逐项并列比较其机制，再分别检视它们是否解决了 Romacs 在 Windows 上遇到的问题。来源：[GNU Emacs](/zh/porting/lisp-depth/gnu-emacs)、[Neomacs](/zh/porting/lisp-depth/neomacs)、[Romacs 的原生栈消耗路径](/zh/porting/lisp-depth/runtime-paths)；数字来自[深度测量](/zh/porting/lisp-depth/measurements)。

## 各用一句话概括架构

| 引擎 | 答案 |
| --- | --- |
| GNU Emacs（C） | 用一个计数器（`max-lisp-eval-depth`）约束 C 递归；在已消除递归的位置使用堆栈（读取器、打印器、标记）；C 栈发生溢出后才捕获故障，并跳转回顶层 |
| Neomacs（Rust） | 用 GNU 式计数器约束 Rust 递归；通过采样式 `stacker` 探测在堆上扩展原生栈；有一条迭代式字节码路径 |
| Romacs v0.3.0 | 先编译再运行：Lisp 调用使用显式 VM 帧和精确根，读取器有策略限制；但**形式**深度在转换与编译过程中仍由原生栈决定 |
| 完成本项工作后的 Romacs | 架构相同，但用常数（`NESTING_LIMIT`）约束形式深度，并在每层扩展原生栈，使栈只随计数增长 |

## 逐项比较机制

| 操作 | GNU Emacs | Neomacs | Romacs 之前 | Romacs 之后 |
| --- | --- | --- | --- | --- |
| 读取嵌套列表 | 在显式堆栈上迭代；无限制 | Rust 递归；无限制、无探测 | Rust 递归并增长；**256**，`reader nesting limit exceeded` | 不变 |
| 求值深层形式 | `eval_sub` 递归；每层计入上限 1,600 | 使用相同计数器的递归，采样增长 | 先转换再编译，两者都是 Rust 递归；**由剩余栈决定** | **计至 16,384**，每层增长 |
| 宽度（`cond`、`and`、`or`） | `Fcond`、`Fand`、`For` 中的循环 | 循环 | 形式路径会生成与宽度等深的 `if` 链 | 所有路径都使用循环 |
| 宏展开 | Lisp 递归与计数器 | 相同 | 顶层：128 层嵌套，栈不足时更少 | 计数器不变；空间检查保留为紧急保护 |
| Lisp 调用 Lisp | C 递归；词法字节码之间复用同一个 C 激活记录 | Rust 递归；一种字节码调用形态采用迭代 | **显式 VM 帧**与计数器；原生栈仅作为底线 | 不变 |
| Lisp → 原生代码 → Lisp | 新的 C 激活记录 | Rust 递归，采样增长 | 低于 256 KiB 时，在新栈段上启动新引擎 | 不变 |
| 绑定、展开清理 | 堆上的 specpdl；执行清理后 `longjmp` | `Vec` specpdl；`Result` | 显式帧；返回一个 `Escape` | 不变 |
| 原生栈溢出 | 故障后捕获；GC 期间致命；Lisp 无法捕获 | 不恢复 | 由剩余栈可能触发的保护在溢出前拒绝，正常使用时也会触发 | 保留保护，普通输入不会触发 |
| 打印 | 显式堆栈；`print-circle` 为 nil 时上限 200，为 t 时无限制 | 递归；同样为 200；为 t 时无限制且无探测 | 递归；无论 `print-circle` 为何都为 **100** | 不变（已记录的差异） |
| `equal` | C 递归；200 | 相同 | 相同，200 | 不变 |
| `sxhash` | 深度 3、长度 7 | 相同 | 相同 | 不变 |
| GC 标记 | 显式栈，仍有部分 C 递归；保守扫描 C 栈 | 工作列表；精确根 | 工作列表；精确根；不扫描原生栈 | 不变 |
| 释放深层结构 | sweep | arena sweep；一个迭代式 `Drop` | Lisp 对象使用 sweep；编译器形式除非经过 `discard`，否则递归释放 | 所有形式都由循环释放 |
| 分派 | 一个 C 函数内的 `switch`/computed-goto 循环 | `match` 循环 | 处理函数通过尾调用交接；Windows 上每 512 tick 轮询并返回驱动器 | 不变；从优化机器码确认上界 |

## GNU 与 Neomacs 是否解决了 Romacs 的问题？

| Romacs 的问题 | GNU Emacs 31.1 | Neomacs 0.0.22 |
| --- | --- | --- |
| 形式深度由原生栈决定 | **否**：由计数器在 1,576 处决定。提高计数器后，C 栈在 28,672 至 34,816 层溢出并返回顶层 | **否**：使用同一计数器。提高后可接受一百万层，因为栈在堆上增长 |
| 宽度变成深度 | 否：可接受一百万个 `cond` 子句或 `and` 参数 | 否 |
| 宽 `and` 终止进程 | 否 | 否 |
| 读取受限 | 无限制 | 无限制，但**读取器会在 176,128 层因栈溢出而崩溃** |
| 打印上限低于 200 | 否：200 | 否：200 |
| Lisp 递归与重入耗尽栈 | **是，在提高计数器后**：7,456 次调用与 5,056 次 `mapcar` 重入时发生 C 栈溢出 | 否：分别在 692,224 与 259,072 处耗尽内存 |

因此，前三个问题是 Romacs 自身特有的；两个参考实现都没有，因为二者的*形式深度*由*计数器*决定，而不是由栈决定。Romacs 的读取限制是固定策略，比 Neomacs 未探测的递归更安全，但低于 GNU 的无限制。在 Lisp 递归方面，Romacs 原本就优于两者：显式帧在所有测试栈上都能达到 1,048,576 次调用。

## 采用了什么，又没有采用什么

| 来源 | 采用 | 未采用及原因 |
| --- | --- | --- |
| GNU | 语义：由一个常数决定深度，所有线程一致；宽度绝不计为深度；`Fcond` 对点分与子句非列表的处理；`equal` 与 `sxhash` 的限制 | C 栈架构与故障后恢复：Romacs 在故障前拒绝，且不需要通过非局部跳转离开 Rust |
| GNU | 把 1,600 作为*参考点* | 不作为 Romacs 的限制：形式经过编译而非解释，编辑器原本已能接受其十倍深度 |
| Neomacs | 使用 `stacker` 在堆区段上增长，Romacs 读取器原本就已采用 | 采样探测：Romacs 在每个编译步骤和转换层都探测，因此不需要自适应预留量；只有增长而没有计数，也只会把限制转移到内存 |
| Neomacs | 字节码栈的预算原则：限制是数字，而不是剩余栈 | 迭代式字节码驱动器：Romacs 的 Lisp 调用原本就使用显式帧 |
| 两者皆非 | | 把更大的线程栈当作修复方案：只会改变限制出现的位置，不会改变决定限制的机制 |

---

<small>更多见：[GNU Emacs 镜像](https://github.com/emacs-mirror/emacs/tree/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798) `d12a1f9f` · [Neomacs](https://github.com/eval-exec/neomacs/tree/221bc13a4142737cafd8138ca108851645ea25c5) `221bc13a` · [上游 Romacs v0.3.0](https://github.com/romacs-org/romacs/tree/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c) `a1abcc8d`</small>
