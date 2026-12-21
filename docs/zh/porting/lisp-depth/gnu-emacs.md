# GNU Emacs：深度与 C 栈

GNU Emacs 是 Romacs 的行为参考。本页记录从镜像修订版 [`d12a1f9f`][gnu] 源码中读取到的深层 Lisp 工作限制方式，以及其官方 Windows 版本（31.1）在与 Romacs 相同探测下的表现。这里关注的是行为而非架构：Romacs 没有复制其中任何实现。

**修订版说明。** Romacs 的测试固定使用 GNU 修订版 `45b0f7699df36b3849edc3bdef37d4cb9e75b9ea`，但公共镜像中没有这个修订版（按 hash 查询 GitHub 的 `emacs-mirror` 与 Savannah，均回复“not our ref”）。`d12a1f9f` 是下游检出旁保留作参考的 GNU 文件修订版；以下每项陈述都针对该源码树。

## 摘要

1. GNU 为读取器（`rdstack`）、打印器（`prstack`）、打印循环结构预处理（`ppstack`）和 GC 标记（`mark_stk`）保留**显式、可在堆上增长的栈**。它们都没有深度限制。
2. 求值器、C 到 Lisp 的调用、`equal`、宏展开和字节编译器都在 **C 栈**上递归（或写成 Lisp）。**一个计数器**负责保护：`lisp_eval_depth` 对 `max-lisp-eval-depth`，默认值为 1,600。
3. 真正的 C 栈溢出会在**故障发生后处理**：备用栈上的信号处理函数（POSIX）或未处理异常过滤器（Windows）跳回命令循环。Lisp 无法捕获它，而且在垃圾回收期间是致命的。

## 读取器

`read0` 是一个迭代函数：此修订版中不存在 `read1`。语法上下文保存在 `enum read_entry_type`（[lread.c 3572–3590][l3572]）；条目位于一个静态栈 `rdstack`（[lread.c 3622–3629][l3622]），由 `xpalloc` 增长且无最大值（[lread.c 3686–3701][l3686]）。开始记号会压入一个条目并跳回 `read_obj`；每完成一个对象，`while` 循环会追加或弹出条目（[lread.c 4263–4374][l4263]）。非局部退出会通过展开条目截回该栈（[lread.c 3734–3736][l3734]），因此嵌套的 `read0` 调用是安全的。GC 会标记存活条目（[lread.c 3631–3664][l3631]）。

剩余的一处 C 递归是 `substitute_object_recurse`（[lread.c 4398–4474][l4398]），用于 `#N=` 标签指向非 cons 对象时：它会递归处理向量槽位、car **和 cdr**，以及字符串属性列表，且没有深度计数器。读取器从不使用 `lisp_eval_depth`。`load` 会拒绝递归加载超过三次的文件（[lread.c 1308–1316][l1308]）：这是计数器，不是栈检查。

## 求值器与计数器

`eval_sub`（[eval.c 2584–2801][e2584]）在 C 栈上递归：subr 参数、宏展开和 lambda 主体都会再嵌套一层 `eval_sub`。计数器只在三个位置递增：

| 位置 | 递增与检查 | 错误 |
| --- | --- | --- |
| `eval_sub` | [eval.c 2604–2610][e2604]，位于 `maybe_quit` 和 `maybe_gc` 之后 | `(excessive-lisp-nesting DEPTH)` |
| `Ffuncall` | [eval.c 3196–3202][e3196] | `(excessive-lisp-nesting DEPTH)` |
| 字节码 `Bcall` | [bytecode.c 783–789][b783] | 普通 `error`，"Lisp nesting exceeds \`max-lisp-eval-depth'"，不含深度数据 |

在 `eval_sub` 中只有 cons 会计数；符号与自求值对象会先返回。默认值为 1,600（[eval.c 4424–4432][e4424]），其文档字符串说明该限制旨在“在无限递归导致真正的 C 栈溢出（这对 Emacs 是致命的）之前帮你捕获它”。条件 `excessive-lisp-nesting` 的父条件是 `recursion-error` 和 `error`（[data.c 4184–4190][d4184]）。发出信号前深度不会递减；`unwind_to_catch` 会恢复捕获者保存的深度（[eval.c 1458][e1458]）。

**预留量。** `lisp-eval-depth-reserve`（200）通过 `max_ensure_room` 向调试器借出深度（+200）、向每个匹配的 `handler-bind` 处理函数借出深度（+200），并向 `signal-hook-function` 借出深度（+20），再由展开条目归还（[eval.c 254–291][e254]、[1964–1976][e1964]、[2011–2026][e2011]）。`condition-case` 处理函数没有预留量：它们在展开之后、捕获者的深度处运行。

**specpdl**（绑定、展开条目、回溯帧）是由 `xpalloc` 增长的堆数组（[eval.c 2565–2580][e2565]）；`max-specpdl-size` 仅作为“现已无效”的过时变量保留。

## 字节码

每个线程有一个固定 4 MiB 的字节码栈（`BC_STACK_SIZE`，[bytecode.c 328–337][b328]）；会越过栈尾的帧发出普通 `(error "Bytecode stack overflow")`（[bytecode.c 510–515][b510]）。词法字节码函数通过 `Bcall` 调用另一个词法字节码函数时，会通过 `goto setup_frame` 复用同一个 C 激活记录（[bytecode.c 805–817][b805]）。其他所有情况（包括 `funcall`、`apply`、`mapcar` 在内的 subr、别名、动态绑定字节码、解释执行的闭包、原生编译函数）都会启动新的 C 激活记录（[bytecode.c 820–824][b820]）。

## C 栈溢出

| 平台 | 机制 |
| --- | --- |
| POSIX | 64 KiB 备用信号栈；GC 期间或主线程之外发生 `handle_sigsegv`（[sysdep.c 1915–1943][s1915]）时致命，否则若故障位于已知栈顶之外、栈大小 1/256 的范围内，就执行 `siglongjmp (return_to_command_loop, 1)`（[sysdep.c 1863–1910][s1863]） |
| Windows | 通过 `SetUnhandledExceptionFilter` 安装的 `my_exception_handler` 在 `EXCEPTION_STACK_OVERFLOW` 时把指令指针改写为 `stack_overflow_handler`（[w32fns.c 12099–12124][w12099]）；该处理函数在 GC 期间终止，否则长跳转到命令循环，并因 MinGW64 的 `longjmp` 会在 Win64 崩溃而使用 `__builtin_longjmp`（[w32fns.c 12077–12089][w12077]）；`_resetstkoflw` 重新设置保护页（[w32fns.c 12057–12075][w12057]） |

这次跳转不经过 `signal_or_quit`，因此 Lisp 处理函数不会看到它。批处理字节编译会关闭恢复机制，理由是“Better crash loudly than attempting to recover from undefined behavior”（宁可明确崩溃，也不要尝试从未定义行为中恢复）（[bytecomp.el 5749–5752][bc5749]）。求值器、读取器、打印器或 `equal` 都没有主动检查 C 栈。Windows 上 `setrlimit` 总是失败，`getrlimit` 报告的是已提交栈（[w32heap.c 484–552][wh484]）；官方 Windows 版本的主线程栈为 8 MiB。

## 非局部退出

处理函数是由 malloc 分配的 `struct handler` 链，包含 `sys_jmp_buf`，以及要恢复的深度、specpdl 索引和字节码帧（[lisp.h 3775–3871][lh3775]）。`unwind_to_catch`（[eval.c 1422–1462][e1422]）在 C 栈仍处于最深处时，**先执行所有清理再跳转**，然后恢复 `lisp_eval_depth` 并长跳转：中间每个 C 帧都会被跳过，不会为其执行任何代码。

## 打印器、`equal`、哈希、复制

| 函数 | 机制 | 限制 |
| --- | --- | --- |
| `print_object`（[print.c 2269–2843][p2269]） | 在 `prstack` 上迭代；仍有少量 C 递归（反引号形式、文本属性） | `print-circle` 为 nil 时嵌套 200：`(error "Apparently circular structure being printed")`（[print.c 2285–2289][p2285]）；为 t 时无限制 |
| `print_preprocess` | 显式 `ppstack`（[print.c 1431–1514][p1431]） | 无 |
| `equal`（`internal_equal_1`，[fns.c 2860–3023][f2860]） | 在 car 和槽位上进行 C 递归、在 cdr 上循环，深度超过 10 后使用配对的 `eq` 哈希表 | 超过 200：`(error "Stack overflow in equal")`（[fns.c 2865–2869][f2865]） |
| `value<` | 带深度预算的 C 递归 | 200："Maximum depth exceeded in comparison"（[fns.c 3116–3119][f3116]） |
| `sxhash` | 有界递归 | 深度 3、长度 7（[fns.c 5338–5343][f5338]）；绝不发出信号 |
| `copy-sequence`、`copy-alist` | 循环 | 遇到环时为 `circular-list` |
| `copy-tree` | Lisp（[subr.el 1002–1028][su1002]） | `max-lisp-eval-depth` |

## 垃圾回收

`process_mark_stack`（[alloc.c 6513–6766][a6513]）对“最常见的对象类型”在显式 `mark_stk` 上进行深度优先处理；缓冲区、帧、窗口、字符表、覆盖层和区间树仍使用 C 递归。根包括 specpdl、字节码栈、读取栈，以及对 C 栈的**保守扫描**（`mark_c_stack`、`mark_memory`，[alloc.c 5027–5260][a5027]）。两个平台上的 GC 期间 C 栈溢出都是致命的。

## 字节编译器与宏展开

两者都以 Lisp 编写，只受 `max-lisp-eval-depth` 约束。`byte-compile-form` 每个嵌套形式递归一次；`and` 和 `or` 通过每个参数自我调用一次的函数编译，所以即使注释写着“We use tail recursion”（我们使用尾递归），长 `and` 仍会每个参数消耗一层（[bytecomp.el 4747–4784][bc4747]）。`macroexp--accumulate` 使用 `while` 遍历长形式列表，因为递归会“对非常长的输入形式产生过深递归”（[macroexp.el 60–93][m60]）；`backquote-list*` 则被特殊处理，因为它会“从相对浅层的输入形式生成极深的展开”（[macroexp.el 425–431][m425]）。

## 实测：Windows 版 GNU Emacs 31.1

使用与 Romacs 相同的探测（[深度测量](/zh/porting/lisp-depth/measurements)），以 `emacs --batch -Q -l` 运行：

| 探测 | 默认设置 | 将 `max-lisp-eval-depth` 提高至 100,000,000 |
| --- | --- | --- |
| 读取嵌套列表 | 1,048,576（探测上限） | — |
| 对嵌套执行 `eval`（`progn`、`1+`、宏展开、lambda 主体） | 1,576，随后 `excessive-lisp-nesting` | 28,672 至 34,816，随后发生 **C 栈溢出**并返回顶层 |
| 含一百万个子句或参数的 `cond`、`and`、`or` | 接受 | 接受 |
| 函数自我调用 | — | 7,456，随后 C 栈溢出 |
| `mapcar` 重入 Lisp | — | 5,056，随后 C 栈溢出 |
| 打印嵌套列表 | 196，随后出现循环结构错误 | 相同 |
| 对嵌套列表执行 `equal` | 196，随后 "Stack overflow in equal" | 相同 |

数字是探测找到的最深成功值；每个探测程序自身也会增加少量层数。

---

<small>更多见：[GNU Emacs 镜像][gnu] `d12a1f9f`</small>

[gnu]: https://github.com/emacs-mirror/emacs/tree/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798
[l3572]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L3572-L3590
[l3622]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L3622-L3629
[l3686]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L3686-L3701
[l4263]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L4263-L4374
[l3734]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L3734-L3736
[l3631]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L3631-L3664
[l4398]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L4398-L4474
[l1308]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lread.c#L1308-L1316
[e2584]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L2584-L2801
[e2604]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L2604-L2610
[e3196]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L3196-L3202
[b783]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/bytecode.c#L783-L789
[e4424]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L4424-L4432
[d4184]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/data.c#L4184-L4190
[e1458]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L1458
[e254]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L254-L291
[e1964]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L1964-L1976
[e2011]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L2011-L2026
[e2565]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L2565-L2580
[b328]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/bytecode.c#L328-L337
[b510]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/bytecode.c#L510-L515
[b805]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/bytecode.c#L805-L817
[b820]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/bytecode.c#L820-L824
[s1915]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/sysdep.c#L1915-L1943
[s1863]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/sysdep.c#L1863-L1910
[w12099]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/w32fns.c#L12099-L12124
[w12077]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/w32fns.c#L12077-L12089
[w12057]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/w32fns.c#L12057-L12075
[bc5749]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/lisp/emacs-lisp/bytecomp.el#L5749-L5752
[wh484]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/w32heap.c#L484-L552
[lh3775]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/lisp.h#L3775-L3871
[e1422]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/eval.c#L1422-L1462
[p2269]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/print.c#L2269-L2843
[p2285]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/print.c#L2285-L2289
[p1431]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/print.c#L1431-L1514
[f2860]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/fns.c#L2860-L3023
[f2865]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/fns.c#L2865-L2869
[f3116]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/fns.c#L3116-L3119
[f5338]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/fns.c#L5338-L5343
[su1002]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/lisp/subr.el#L1002-L1028
[a6513]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/alloc.c#L6513-L6766
[a5027]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/src/alloc.c#L5027-L5260
[bc4747]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/lisp/emacs-lisp/bytecomp.el#L4747-L4784
[m60]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/lisp/emacs-lisp/macroexp.el#L60-L93
[m425]: https://github.com/emacs-mirror/emacs/blob/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798/lisp/emacs-lisp/macroexp.el#L425-L431
