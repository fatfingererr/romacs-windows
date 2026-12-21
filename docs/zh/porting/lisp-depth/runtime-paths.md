# Romacs 的原生栈消耗路径

Romacs 会先编译每个形式，再加以运行。只要该管线的某个步骤或其生成的代码在 Rust 中递归，就会消耗原生栈。本页依据上游 v0.3.0 加 Windows 移植的代码梳理这些路径，并说明计数与增长改动前后的各项边界。

## 形式如何运行

1. **读取。** 文本变成 Lisp 数据对象（`reader/parse.rs`、`form_inner`）。
2. **数据对象转换。** 数据对象变成编译器的 `Form`（`reader/mod.rs`、`datum_form`），或由编译器原地读取（*节点路径*，`node.rs`、`expr_value`）。
3. **宏展开。** 宏在此过程中展开；以 Lisp 编写的展开器会在新引擎中运行。
4. **编译。** 编译器（`compile.rs`、`expr`）把形式降级为线程化代码。
5. **执行。** 线程化代码在 `threaded/` 中运行：每条指令的处理函数通过尾调用交接给下一条。Lisp 调用 Lisp 会压入显式 VM 帧（`mutator_rest.frames`）；只有经由原生代码再返回 Lisp 的调用（调用 Lisp 的原语、`load`、`eval`、宏展开器）才会在原生栈上启动另一个引擎。

以下所有内容都受两个事实影响。第一，**Lisp 递归不是原生递归**：函数自我调用一百万次消耗的是堆，而不是栈。第二，**每个形式在运行前都会经过两次 Rust 递归**，一次转换、一次编译，因此*形式*深度不同于*调用链*深度，原本是一个原生栈问题。

## 十四条路径

| # | 路径 | 位置 | 构成 | 之前的边界 | 之前在所有线程上相同吗？ | 之后 |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | 读取器 | [`reader/parse.rs`][parse] | Rust 递归，`stacker::maybe_grow`（512 KiB 预留区、2 MiB 区段） | 256 层，`(invalid-read-syntax "reader nesting limit exceeded at byte N")` | 是 | 不变：上游有文档的策略限制 |
| 2 | 数据对象转为 `Form` | [`reader/mod.rs`][readermod] `datum_form` | Rust 递归；增长至 256 层；之后不再增长，由 `native_stack_room`（剩余 128 KiB）决定 | "source nesting limit exceeded" | **否**：256 KiB 时 928 层、1 MiB 时 1,156 层、8 MiB 时 3,952 层、64 MiB 时 16,960 层（开发构建） | 计至 16,384，每层增长 |
| 3 | 宏展开 | `expand.rs`、[`loader/toplevel.rs`][toplevel] | 编译器中通过新引擎运行 Lisp；顶层使用带计数器和空间检查的循环 | 128 层顶层嵌套展开，空间不足时更少 | 顶层为否 | 计数器不变；空间检查保留为紧急保护 |
| 4 | 编译器遍历 | [`compile.rs`][compile] `expr`、[`node.rs`][node] `expr_value` | Rust 递归；在下游额度用尽前使用区段（从编译起点向下最多 9 MiB），之后由剩余空间决定 | "native stack exhausted while compiling Lisp" | **否**：8 MiB 时 2,800 层、64 MiB 时 11,584 层（开发构建） | 计至 16,384 个步骤，每步增长 |
| 4a | 宽度变成深度 | [`expand/flow.rs`][flow] `Form` 路径上的 `cond`、`and_or` | 含 N 个子句的 `cond` 变成 N 层嵌套 `if`；含 N 个参数的 `and` 或 `or` 也一样，并在每层复制剩余参数 | 同路径 4 | 否：256 KiB 时 `cond` 为 2,104 个子句，64 MiB 时为 14,464 个；`and`/`or` 的内存随宽度平方增长 | 使用循环，与节点路径原本的做法相同（[`node/control.rs`][control] `expr_cond`、`short_circuit`） |
| 5 | 字节码编译 | GNU 的 `bytecomp.el`，作为 Lisp 运行 | Lisp 递归 | `max-lisp-eval-depth` | 是 | 不变 |
| 6 | VM 分派 | `threaded/` | 处理函数通过尾调用交接；Windows 上每 512 tick 轮询并返回驱动器 | 由轮询与尾调用决定 | 需在优化构建上验证 | 已通过读取优化机器码验证；见 [Windows 优化构建的指令分派](/zh/porting/lisp-depth/optimized-dispatch) |
| 7 | Lisp 调用帧 | [`threaded/frames.rs`][frames] | 显式 VM 帧；`depth_room` 先检查计数器，再检查原生栈底线 | `max-lisp-eval-depth`，然后 `excessive-lisp-nesting` | 是：所有测试栈上都可达到 1,048,576 层调用，约使用 439 MB 堆 | 不变 |
| 8 | 动态与词法绑定 | 帧与寄存器 | 显式结构 | 内存 | 是 | 不变 |
| 9 | 非局部退出 | `threaded/unwind.rs` | 通过引擎返回一个 `Escape` | 无 | 是 | 不变 |
| 10 | 原生原语调用 | `prims/`、`prim/leaf/` | 叶子原语运行后返回；调用 Lisp 的原语返回延续 | 无 | 是 | 不变 |
| 11 | Lisp → 原生代码 → Lisp | [`threaded/entry.rs`][entry] `execute_entry` | 原生栈上的新引擎；剩余空间不足 256 KiB 时使用新的 2 MiB 区段 | `max-lisp-eval-depth`，然后是内存 | 是：所有栈上 `mapcar` 递归均达 753,664 层，随后触及 1.5 GB 探测上限 | 不变 |
| 12 | GC 根与追踪 | `gc/`、`handle.rs`、`brand.rs` | 精确根；以工作列表标记；不扫描原生栈 | 无 | 是：所有环境中都能回收 1,048,576 层的列表 | 不变 |
| 13 | 打印 | [`eval_data/print_body.rs`][print] | Rust 递归 | 100 层，"print nesting limit exceeded" | 是 | 不变：已记录与 GNU（200）的差异 |
| 13 | `equal` | [`hash/equal.rs`][equal] | car 上递归、cdr 上循环，深度超过 10 后使用配对表 | 200，"Stack overflow in equal"（沿用 GNU） | 是 | 不变 |
| 13 | `sxhash` | `hash/keys.rs` | 深度 3、长度 7（沿用 GNU） | | 是 | 不变 |
| 13 | `copy-tree` | `lisp/subr.el` | Lisp | `max-lisp-eval-depth` | 是 | 不变 |
| 13 | `Form` 克隆、字面量 | `repr.rs` `Clone`、`eval_depth::grown`、`data.rs` | Rust 递归，无限制增长 | 形式的深度 | 是 | 不变；现在因路径 2 与 4 限制深度而有界 |
| 13 | `Form` 释放 | [`repr.rs`][repr] | 编译器产生的形式使用循环（`discard`）；**其他所有形式仍按普通方式递归释放** | 形式的深度 | 未检查 | 所有形式都通过循环释放（`Drop for Form`） |
| 13 | 遍历形式 | 反引号的 `process`（`expand.rs`）、源码缓存的 `contains_identity`、`collect_symbols`、`form_json`（`source_cache.rs`）、窗格标题的 `humanise_mode_name` | Rust 递归，不增长 | 形式的深度 | 未检查 | 逐层增长；缓存不为深度超过 256 的形式生成戳记 |
| 14 | 退出与轮询 | `threaded/poll.rs`、`quit/poll.rs` | 引擎每 `POLL_TICKS` 轮询；Rust 循环调用 `native_poll` | | 是 | 不变；编译器自身循环仍不轮询 |

**保留的紧急保护。** 引擎的原生栈底线（`depth_room_cold`、`poll_resume`）、[`eval_depth.rs`][evaldepth] 中 128 KiB 的 `NATIVE_STACK_HEADROOM`、顶层展开空间检查，以及线程栈边界未知时的 "native stack exhausted while compiling Lisp"。路径 2、3、4 改由计数器约束后，普通输入不再由这些保护决定是否接受。

**这项工作之前就已经正确的部分。** 读取器的增长、数据对象转换至 256 层、求值器的显式帧、回收器的工作列表与精确根，以及重入时使用的新区段。它们在任何探测中都没有失败或崩溃。

## 实际的问题是什么

1. **路径 2、4、4a**：形式是否被接受，取决于运行线程剩余多少原生栈。
2. **路径 6**：Windows 优化代码的原生栈上界依赖轮询返回，以及编译器在处理函数之间生成 `jmp`；此前尚未在 v0.3.0 构建上检查。
3. **路径 13，释放与遍历**：当路径 2 与 4 会提前阻止深层形式时没有问题；但固定为 16,384 的限制让深层形式也能在小栈线程上通过后，就不再安全。
4. **并非原生栈问题，但限制低于 GNU**：读取（256 对无限制）与打印（100 对 200）。在所有平台上都一致；已记录，未改动。

---

<small>更多见：[上游 `romacs-vm` 源码][vmsrc] `a1abcc8d`</small>

[vmsrc]: https://github.com/romacs-org/romacs/tree/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src
[parse]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/reader/parse.rs
[readermod]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/reader/mod.rs
[toplevel]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/loader/toplevel.rs
[compile]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/compile.rs
[node]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/node.rs
[flow]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/expand/flow.rs
[control]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/node/control.rs
[frames]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/threaded/frames.rs
[entry]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/threaded/entry.rs
[print]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/eval_data/print_body.rs
[equal]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/hash/equal.rs
[repr]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/repr.rs
[evaldepth]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/eval_depth.rs
