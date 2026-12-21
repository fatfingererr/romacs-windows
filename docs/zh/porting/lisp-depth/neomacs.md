# Neomacs：深度与原生栈

Neomacs 是第二个参考实现：与 Romacs 一样，它也是以 Rust 编写的 Emacs Lisp 机器。本页记录从 [`221bc13a`][neo] 源码（稀疏副本：不含 `lisp/` 树与 `neovm-worker` 源码）中读取到的深层 Lisp 工作限制方式，以及其 Windows 发布版 0.0.22 在与 Romacs 相同探测下的表现。

## 摘要

Neomacs **并未**消除原生递归。树遍历求值器、读取器、打印器和 `equal` 仍保留 Rust 递归；它采用 GNU 方式计算求值深度，并通过**采样式** `stacker` 探测把求值器的递归移到新的堆栈区段。只有一种常见形态的字节码间调用真正采用迭代，使用显式帧向量。相对而言，其回收器使用基于精确根的工作列表，从不扫描原生栈。

## 读取器

采用递归下降，没有深度字段，也没有栈探测（[`value_reader/mod.rs` 1094–1155][r1094]、[1814–1875][r1814]）：`(` 调用 `read_list`，后者为每个元素调用 `read_form`（[1964–2040][r1964]）；列表*长度*由循环处理，*嵌套*则由递归处理。在读取器与打印器中搜索 `maybe_grow`、`stacker` 和 `remaining_stack` 均无结果。只有最外层 `load` 会在每个文件外包一层探测（[`load/mod.rs` 2606–2613][ld2606]），无法保护文件内的深层形式。一些辅助遍历在某个问题指出递归“could exhaust the evaluator stack”（可能耗尽求值器栈）后改成了工作列表（[`reader/mod.rs` 1085–1140][lr1085]）。

## 求值器

`eval_sub` → `eval_cons_dispatch` → `eval_cons_form` → 特殊形式或 `apply_lambda` → 再次 `eval_sub`（[`tree_walk.rs` 110–216][tw110]）：普通递归，没有蹦床或延续。

**计数器。** `max-lisp-eval-depth` 为 1,600，`lisp-eval-depth-reserve` 为 200（[`construct.rs` 1611–1612][c1611]）；求值、`funcall` 和字节码 `Bcall` 共用一个 `Context::depth`；每层递增并比较一次（[`tree_walk.rs` 258–266][tw258]）；`excessive-lisp-nesting` 附带深度数据（[`tree_walk.rs` 274–317][tw274]）。

**采样增长。** 深度 16 时探测一次，之后每 16 层探测一次，预留区为 128 KiB，区段为 2 MiB（[`eval/mod.rs` 321–326][em321]）。探测函数 `maybe_grow_tracking_jit_limit`（[`native_stack.rs` 117–181][ns117]）测量两次采样间消耗的栈，并把预留量提高到 `max(red_zone, 1 MiB) + 2 × interval`。其设计注释解释了原因：固定 128 KiB 的预留区曾让**开发构建在两次采样之间越过保护页**（[`native_stack.rs` 57–75][ns57]）。增长在 `catch_unwind` 内运行 `stacker::grow`，并在每次退出时恢复 JIT 栈限制。从 Rust 进入的调用（`funcall`、`apply`、`mapcar` 式回调、排序和 assoc 谓词）也采用同样的探测。

## 字节码

分派是在循环内对解码后的 `Op` 执行 `match`（[`bytecode/vm.rs` 6202][vm6202]、[7096][vm7096]）：没有处理函数表，也没有尾调用线程化。`Op::Call` 调用*获准的*字节码被调用方时，会递增深度、计入字节码栈、压入 `InterpreterFrame`，然后继续外层循环（[`vm.rs` 7606–7741][vm7606]）：没有 Rust 帧。注释说明了目的：GNU 在 C 栈上递归，“代价是深层 Lisp 递归会使该栈溢出，而这个迭代驱动器正是为了避免这种情况”（[`vm.rs` 1787–1791][vm1787]）。获准条件很窄：无环境、无 `&rest`、参数在栈上、代码经过验证（[`vm.rs` 5121–5197][vm5121]）；其他所有调用都会经由 Rust 递归（[`vm.rs` 7743–7754][vm7743]）。GNU 的 4 MiB 字节码栈被建模为字节预算而非原生栈，因此 `Bytecode stack overflow` 在所有层级中都出现在相同深度（[`vm.rs` 2922–3042][vm2922]）。Cranelift JIT 叶子函数仍使用原生递归，由入口检查保护；剩余空间低于 1 MiB 时回退到解释器。

## 原生栈配置

| 机制 | 数值 |
| --- | --- |
| 求值与字节码入口的采样式 `stacker` 探测 | 从深度 16 开始，每 16 层一次；预留量至少 1 MiB，可自适应；区段为 2 MiB |
| 每个加载文件及 loadup 时的 `stacker::maybe_grow` | 128 KiB 预留区，2 MiB 区段 |
| Windows 主线程栈，由链接器标志设置（[`build.rs` 270–272][b270]） | `/STACK:134217728`（128 MiB） |
| GUI 求值器线程 | 64 MiB |
| 提高 `RLIMIT_STACK`（Unix） | 128 MiB，以实际可用空间为上限 |

溢出后不会恢复：在 Unix 上，真正触及保护页会进入 Rust std 的栈溢出检测器。Neomacs 的 `.cargo/config.toml` 写着“Conservative GC scans the main thread stack, so we avoid stacker::maybe_grow”（保守 GC 会扫描主线程栈，所以我们避免使用 stacker::maybe_grow）；这条注释已经过时，Romacs 中相同的注释也一样。

## 打印器、`equal`、哈希

| 函数 | 机制 | 限制 |
| --- | --- | --- |
| 打印器（[`print/mod.rs` 1891–3127][pr1891]） | Rust 递归；列表长度使用带 Brent 式环检测的循环 | `print-circle` 为 nil 时为 200：循环结构错误；为 t 时**无限制且无探测** |
| `equal`（[`value/mod.rs` 5674–5760][v5674]） | car 上递归、cdr 上循环，深度超过 10 后使用配对集合 | 200："Stack overflow in equal" |
| 用于 `equal` 表的 `sxhash` | 有界 | 深度 3、长度 7，沿用 GNU |
| `copy-keymap` | 递归 | 在 100 处静默截断 |

## 回收与销毁

标记过程会排空灰色工作列表；cons 主链通过循环遍历（[`gc/mark_sweep.rs` 2720–2735][gc2720]）。根从显式栈枚举（[`eval/gc_pacing.rs` 199–330][gp199]）：VM 根帧、临时值、字节码缓冲区、条件栈、specpdl、挂起线程和进行中的非局部退出；Rust 持有的值使用作用域影子栈和 RAII 根作用域。“根管理是精确的，不扫描 Rust 栈。”对象是单字 `Copy` 值的 arena 槽位且没有 `Drop`，因此释放深层结构绝不递归；唯一的递归 Rust 树 `HashKey` 具有迭代式 `Drop`（[`value/mod.rs` 2467–2483][v2467]）。

## 实测：Windows 版 Neomacs 0.0.22

使用与 Romacs 相同的探测，以 `neomacs --batch -Q -l` 运行：

| 探测 | 默认设置 | 提高 `max-lisp-eval-depth` 后 |
| --- | --- | --- |
| 读取嵌套列表 | **176,128，随后进程因原生栈溢出而崩溃** | — |
| 对嵌套执行 `eval` | 1,576，随后 `excessive-lisp-nesting` | 1,048,576（上限）：其栈在堆上增长 |
| 一百万宽度的 `cond`、`and`、`or` | 接受 | 接受 |
| 函数自我调用 | — | 692,224，随后内存耗尽 |
| `mapcar` 重入 Lisp | — | 259,072，随后内存耗尽 |
| 打印、`equal` | 196，随后出现 GNU 的错误 | 相同 |

## 对 Romacs 的启示

1. “在堆上扩展栈”只在设有探测的位置有效；Neomacs 正是在未探测的读取器中崩溃。
2. 采样探测需要能覆盖两次采样之间栈消耗量的预留空间；固定预留区在 Neomacs 的开发构建中失效。Romacs 改为在**每一层**探测，代价是每层读取一次栈指针，但不需要自适应预留量。
3. 建模为预算的限制（Neomacs 的字节码栈）在所有层级和系统上都一致；以剩余栈为限制则不一致。这正是[计数与增长设计](/zh/porting/lisp-depth/design)应用于形式深度的原则。
4. 来自显式栈的精确根，让回收器可以安全地配合栈切换。Romacs 原本就具备这一条件。

---

<small>更多见：[Neomacs][neo] `221bc13a`</small>

[neo]: https://github.com/eval-exec/neomacs/tree/221bc13a4142737cafd8138ca108851645ea25c5
[r1094]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/value_reader/mod.rs#L1094-L1155
[r1814]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/value_reader/mod.rs#L1814-L1875
[r1964]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/value_reader/mod.rs#L1964-L2040
[ld2606]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/lisp/load/mod.rs#L2606-L2613
[lr1085]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/lisp/reader/mod.rs#L1085-L1140
[tw110]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/tree_walk.rs#L110-L216
[c1611]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/construct.rs#L1611-L1612
[tw258]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/tree_walk.rs#L258-L266
[tw274]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/tree_walk.rs#L274-L317
[em321]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/mod.rs#L321-L326
[ns117]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/native_stack.rs#L117-L181
[ns57]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/native_stack.rs#L57-L75
[vm6202]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L6202
[vm7096]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L7096
[vm7606]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L7606-L7741
[vm1787]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L1787-L1791
[vm5121]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L5121-L5197
[vm7743]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L7743-L7754
[vm2922]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L2922-L3042
[b270]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neomacs/build.rs#L270-L272
[pr1891]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/lisp/print/mod.rs#L1891-L3127
[v5674]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-value/src/value/mod.rs#L5674-L5760
[gc2720]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-value/src/tagged/gc/mark_sweep.rs#L2720-L2735
[gp199]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/gc_pacing.rs#L199-L330
[v2467]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-value/src/value/mod.rs#L2467-L2483
