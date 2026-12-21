# Lisp 嵌套深度

Lisp 形式可以嵌套多深、展开多宽，是一个具有语义答案的资源问题。本组文档记录针对原生 Windows 的完整研究：Romacs 在哪些路径消耗原生栈、GNU Emacs 与 Neomacs 如何处理同一问题、在三者上实测得到的结果，以及让任何线程、构建和操作系统都得到相同答案的设计。

**一句话说明问题。** 在这项工作之前，Romacs 是否接受深度嵌套的形式，取决于运行线程碰巧还剩多少原生栈：同一个 `(1+ (1+ … 0))`，在 Windows 主线程仅有 1 MiB 栈的优化命令行程序中，嵌套到 1,216 层就会被拒绝；在优化编辑器的 64 MiB 求值器线程中，却能接受到 22,912 层；而过宽的 `and` 甚至可能终止整个进程。

**一句话说明答案。** 现在，数据对象转换为编译器形式以及每个编译步骤，都统一计入常数 `NESTING_LIMIT`（16,384）；原生栈不足时，就在堆区段上扩展；宽度由循环编译；形式也由循环释放。因此，同一个形式在任何环境中都会得到相同的值，或相同且可捕获的 `(error "source nesting limit exceeded")`。

## 状态

| | |
| --- | --- |
| 基线 | 上游 Romacs v0.3.0 [`a1abcc8d`][v030]，加上 Windows 移植与已签名的终端工作；下游 commit `1321fd4ccac237d5cecead484452e4f496f4b6cd` |
| 候选版本 | 两个未签名的下游 commit，最后一个为 `0d89782531023ec494d94e117a880b7c0dc01789`；树为 `5f4b99150a00bab57efdb1f9d0b478de1052a9b0` |
| 状态 | 2026 年 12 月 21 日，等待所有者审核。**尚未发布**：候选 commit 不在任何公共远端，因此本组文档仅以 hash 引用。上游、GNU Emacs 与 Neomacs 的引用均为永久链接 |
| 范围 | 仅 `crates/romacs-vm`：13 个生产代码文件（+288/−162 行）、4 个测试文件、1 条差异记录。没有新增包、`unsafe`、线程、解释器或垃圾回收器 |

## 阅读路径

1. [Romacs 的原生栈消耗路径](/zh/porting/lisp-depth/runtime-paths)：Lisp 程序可能消耗原生栈的十四条路径，以及其中哪些曾受线程影响。
2. [GNU Emacs](/zh/porting/lisp-depth/gnu-emacs)：C 参考实现——一个计数器、读取器与打印器的堆栈，以及 C 栈溢出后的恢复。
3. [Neomacs](/zh/porting/lisp-depth/neomacs)：Rust 参考实现——保留递归，通过采样探测在堆上扩展栈，并有一条迭代式字节码路径。
4. [三种引擎对比](/zh/porting/lisp-depth/comparison)：逐项比较机制，以及每种引擎是否解决了 Romacs 遇到的问题。
5. [深度测量](/zh/porting/lisp-depth/measurements)：探测工具与所有数据表——开发和优化构建、四种栈大小、GNU 31.1 与 Neomacs 0.0.22。
6. [嵌套资源契约](/zh/porting/lisp-depth/resource-contract)：每项操作受哪个限制约束，以及为什么选择 16,384。
7. [计数与增长设计](/zh/porting/lisp-depth/design)：实现机制、对应代码，以及被替换的旧机制。
8. [Windows 优化构建的指令分派](/zh/porting/lisp-depth/optimized-dispatch)：从机器码确认优化线程化代码的原生栈上界。
9. [验证](/zh/porting/lisp-depth/verification)：测试、变异、审核、测试语料、性能与中断。
10. [限制与待决问题](/zh/porting/lisp-depth/open-questions)：这项工作刻意保留的部分，以及过程中发现的问题。

## 术语

| 术语 | 本文含义 |
| --- | --- |
| 深度 | 形式嵌套的层数：`(f (f (f x)))` 的深度为 3 |
| 宽度 | 一个形式包含的操作数或子句数量：含 100,000 个参数的 `and` 很宽，但并不深 |
| 数据对象转换 | 把 Lisp 值（`read` 的返回值或宏展开结果）转换为编译器的 `Form` 树 |
| 编译步骤 | 编译器对形式的一次递归调用（`Vm::expr`、`Vm::expr_value`）。普通调用每层消耗一步；编译器重写的形式会消耗更多步骤 |
| 预留区 | 步骤原地执行前，原生栈必须保留的空闲空间 |
| 区段 | 剩余空间小于预留区时，`stacker` 切换过去作为栈使用的一块堆内存；在 Windows 上是光纤的栈，会整体提交 |
| 策略限制 | Romacs 选择的固定、有文档且可捕获的限制，在所有环境中一致 |
| 紧急保护 | 在原生栈耗尽前拒绝继续执行，仅作为防护保留；处于支持深度内的普通输入不应触发它 |

## 关键数字

| 探测（优化构建） | 之前：1 MiB 线程 | 之前：64 MiB 线程 | 之后：所有线程 |
| --- | --- | --- | --- |
| 对 `1+` 嵌套执行 `eval` | 1,216 | 22,912 | 16,192 |
| 对 `progn` 嵌套执行 `eval` | 1,216 | 35,200 | 16,192 |
| 宽 `cond` | 4,864 个子句 | 32,512 | 达到 1.5 GB 探测上限前为 692,224 |
| 宽 `and` | 3,520 个参数 | 7,840，随后内存耗尽；100,000 会终止进程 | 一百万个参数耗时 1.53 秒 |
| GNU Emacs 31.1，对 `1+` 嵌套执行 `eval` | 1,576（`excessive-lisp-nesting`） | | |

16,192 是探测程序通过二分查找得到的限制，误差在 2% 以内（见[深度测量](/zh/porting/lisp-depth/measurements)）。

---

<small>更多见：[上游 Romacs v0.3.0][v030] `a1abcc8d` · [GNU Emacs 镜像][gnu] `d12a1f9f` · [Neomacs][neo] `221bc13a`</small>

[v030]: https://github.com/romacs-org/romacs/tree/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c
[gnu]: https://github.com/emacs-mirror/emacs/tree/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798
[neo]: https://github.com/eval-exec/neomacs/tree/221bc13a4142737cafd8138ca108851645ea25c5
