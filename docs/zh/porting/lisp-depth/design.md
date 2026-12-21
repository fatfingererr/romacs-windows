# 计数与增长设计

这项设计让**计数**决定形式可以嵌套多深，再让**原生栈随计数增长**，在空间不足时使用堆内存。它不新增包、`unsafe`、线程或解释器：增长由读取器原本就使用的 `stacker` 完成。以下代码引自候选树 `5f4b9915`（下游，尚未发布）；上游文件链接指向 v0.3.0。

## 权衡过的方案

| 方案 | 优点 | 缺点 | 用于 |
| --- | --- | --- | --- |
| A. 更大的栈（线程大小、`/STACK`、更多区段） | 无需改代码 | 只改变限制出现的位置，不改变决定限制的机制；编辑器已有 64 MiB，仍与命令行不同 | 无 |
| B. 显式遍历栈 | 深度消耗堆而非栈 | 数据对象转换需要逐层保留反引号层级、引用身份与拼写决策，约需 150 行状态机才能得到相同结果；显式栈编译器则要重新设计 `compile.rs` 和 `node/` | **宽度**（节点路径原本就有循环）与**释放** |
| C. VM 帧与延续 | 已是 Lisp 调用 Lisp 的方式 | 编译器与转换器不是 Lisp | Lisp 调用，不变 |
| D. 结构上有界的分派 | 上界不依赖代码生成 | | 保留备用；机器码显示这些构建并不需要 |
| **计数加保证增长** | 由常数决定；内存 = 深度 × 帧，并受常数约束 | 病态形式需要栈区段（开发构建达到限制时约有 96 MiB 帧） | **形式深度**，用于转换与编译 |

## 计数

```rust
// eval_depth.rs
pub(crate) const NESTING_LIMIT: usize = 16_384;
pub(crate) const NESTING_EXCEEDED: &str = "source nesting limit exceeded";

thread_local! {
    /// The compile steps open on this thread: a compile begun inside another
    /// (a macro's expander compiling) counts on from it, as its frames sit
    /// on the same stack.
    static COMPILE_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One open compile step: the count it took is given back when it drops,
/// unwinding too.
pub(crate) struct Step(usize);
impl Drop for Step {
    fn drop(&mut self) { COMPILE_STEPS.set(self.0); }
}

pub(crate) fn compile_step_open() -> Result<Step> {
    let open = COMPILE_STEPS.get();
    if open >= NESTING_LIMIT {
        return Err(NESTING_EXCEEDED.into());
    }
    COMPILE_STEPS.set(open + 1);
    Ok(Step(open))
}
```

- **按线程计数**，因为栈也按线程划分；在另一个编译内部开始的编译（会编译的 Lisp 宏展开器）接续其计数，因为它们的帧位于同一栈上。
- **由保护对象恢复**，因此每次退出（错误、穿过编译器的 `throw`、Rust panic）都会归还计数。被拒绝的步骤不改变计数。
- **每步一次比较和两次线程局部访问**，这是热路径上唯一的额外成本。

数据对象转换使用自己的 `depth` 参数（正在转换的层级）计数，并在上游原本检查栈的位置，以同一个常数拒绝（[`reader/mod.rs`][readermod] `datum_form`）：

```rust
// GNU's eval has no nesting limit of its own, only the C stack: a
// macro's expansion may nest deeper than any source does, so the
// limit is the compiler's, the same on every stack, not the reader's.
if depth >= crate::eval_depth::NESTING_LIMIT {
    return Err("source nesting limit exceeded".into());
}
```

## 栈随计数增长

每个编译步骤在至少剩有 512 KiB 预留区时原地运行，否则在新的 2 MiB 区段上运行：

```rust
// compile.rs
pub(crate) fn expr(&mut self, b: &mut Builder, f: &Form) -> Result<usize> {
    let _step = eval_depth::compile_step_open()?;
    if eval_depth::compile_room() { self.expr_inner(b, f) } else { self.expr_stepped(b, f) }
}

// eval_depth.rs
const COMPILE_RED_ZONE: usize = 512 * 1024;
const COMPILE_SEGMENT: usize = 2 * 1024 * 1024;

pub(super) fn compile_room() -> bool {
    stacker::remaining_stack().is_some_and(|room| room >= COMPILE_RED_ZONE)
}

#[cold]
#[inline(never)]
pub(super) fn compile_step<T>(run: impl FnOnce() -> Result<T>) -> Result<T> {
    if stacker::remaining_stack().is_none() {
        return Err(COMPILE_EXHAUSTED.into()); // only where the stack bound is unknown
    }
    stacker::grow(COMPILE_SEGMENT, run)
}
```

节点路径（`Vm::expr_value`）以相同方式开启步骤。转换在**每一层**使用读取器的预留区与区段进行增长（`grown_datum_form` 中的 `stacker::maybe_grow`）；上游原本只增长到 256 层，之后便由栈剩余空间决定。不计数的形式遍历（克隆、字面量、反引号遍历）使用较轻量的辅助函数：

```rust
const TREE_RED_ZONE: usize = 128 * 1024;
pub(crate) fn grown<T>(run: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(TREE_RED_ZONE, COMPILE_SEGMENT, run)
}
```

计数为深度设定上界，也为区段设定上界；区段会随遍历返回而释放。增长不会进入 Lisp，也不会触发回收。在 Windows 上，区段是光纤的栈，Windows 会整体提交。

**为什么每一步都探测，而不像 Neomacs 每十六步探测一次**：一次探测只是读取栈指针和线程栈限制，成本低于一个步骤；每步探测也不需要自适应预留量来覆盖两次采样之间的栈消耗，而 Neomacs 的开发构建正是在这里失败。

## 由循环编译宽度

在节点路径（原地编译数据对象）上，上游原本就通过循环编译 `and`、`or` 和 `cond`（[`node/control.rs`][control]：`short_circuit`、`expr_cond`）。在 `Form` 路径上，它们会经过 `expand` 的重写（[`expand/flow.rs`][flow]），把 N 个子句变成 N 层嵌套 `if`，并在每层复制剩余参数。候选版本把 `Form` 路径也导向同样的循环：

```rust
// compile.rs, called first in expr_unexpanded
fn expr_wide(&mut self, b: &mut Builder, f: &Form) -> Option<Result<usize>> {
    let Form::List(items) = f else { return None };
    let Some((Form::Sym(head), args)) = items.split_first() else { return None };
    if !matches!(head.as_str(), "and" | "or" | "cond") {
        return None;
    }
    let nodes = node::form_nodes(args);
    match (head == "cond").then(|| nodes.iter().position(|&clause| self.node_items(clause).is_err())) {
        Some(Some(cut)) => self.expr_cond_cut(b, items, cut),
        _ => Some(self.datum_rewrite(b, Node::F(f), head, &nodes)),
    }
}
```

**不是正规列表的 `cond` 子句。** GNU 的 `Fcond` 只有在*到达*非列表子句时才发出 `(wrong-type-argument listp CLAUSE)`，而点分子句 `(TEST . X)` 按其列表部分运行（`(TEST . X)` 为 nil，`(TEST B . X)` 为主体）。上游的 `flow::cond` 重现了这一行为。循环只接受正规列表子句，因此 `expr_cond_cut` 会在第一个其他子句处切开 `cond`：

| 形式 | 编译为 |
| --- | --- |
| `(cond C0 … Ck-1 BAD Ck+1 …)`，k > 0 | `(cond C0 … Ck-1 (t (cond BAD Ck+1 …)))`，前 k 个子句由循环处理 |
| `(cond BAD C1 …)` | `(cond BAD (t (cond C1 …)))`，经由上游未改动的 `flow::cond`，对 `BAD` 发出信号或加以运行 |
| `(cond BAD)` | 与之前一样使用上游重写 |

每个内层 `cond` 又会在自己的下一个异常子句处切开，因此 `cond` 的嵌套层数取决于非列表子句数量，而不是宽度。结果和求值顺序与 GNU 相同；探测检查 `(cond (t 1) 5)` → 1（未到达的异常子句）、`(cond (t . x))` → nil、`(cond (t 3 . x))` → 3、切点后的单测试子句，以及在中间和开头含点分或非列表子句的 200,000 子句形式。上游的 `flow::cond` 和 `and_or` 保持不变。

## 所有形式都通过循环释放

`Form` 的嵌套深度与数据对象相同，现在即使在 256 KiB 线程上也可能达到 16,384 层。Rust 的释放胶水原本每层递归一次。`Drop for Form`（候选版本的 [`repr.rs`][repr]）通过循环释放，对不含嵌套列表的形式不分配任何内存：

```rust
impl Drop for Form {
    fn drop(&mut self) {
        let nested = match self {
            Self::List(items) | Self::Vector(items) => items.iter().any(|f| !f.is_leaf()),
            Self::Dotted(items, tail) => !tail.is_leaf() || items.iter().any(|f| !f.is_leaf()),
            _ => false,
        };
        if !nested {
            return;
        }
        let mut pending = Vec::new();
        self.take_children(&mut pending);
        while let Some(mut form) = pending.pop() {
            form.take_children(&mut pending);
        }
    }
}
```

带 `Drop` 的类型不能通过移动来解构，因此九处原本通过移出所有权拆解形式的代码，现在改为借用形式，再用 `take_items` 和 `take_tail` 取出各部分。编译器原本只用于自身形式的循环 `Form::discard` 已移除。

## 其他形式遍历

| 遍历 | 改动 |
| --- | --- |
| 反引号展开（`expand.rs`、`Walk::process`） | 在增长的栈上逐层处理 |
| 源码缓存的 `contains_identity`、`collect_symbols` | 保留上游递归，每层增长 |
| 源码缓存的结构键（`form_stamp`，经由 `serde_json`） | 深度超过 256 层的形式不生成键（`stamp_depth`），因此不缓存；生成键时按形式深度配置栈空间：64 KiB 加每层 8 KiB，使浅形式原地生成戳记，256 层形式在新区段上生成 |
| 窗格标题的 `humanise_mode_name` | 逐层增长 |
| 函数编解码器与冻结代码 | 不变：它们只会看到 lambda 列表，其元素已检查为符号 |

## 移除了什么，保留了什么

| 移除 | 不再需要的原因 |
| --- | --- |
| 下游编译额度（`COMPILE_STACK`、`COMPILE_SEGMENTS`、`Allowance`）：从编译起点向下最多 9 MiB 的区段，之后按剩余空间拒绝 | 计数已为区段设定上界 |
| 转换的 256 层增长上限及 `native_stack_room` 拒绝 | 由计数决定，每层增长 |
| `Form::discard` | 所有形式都通过循环释放 |

| 保留 | 原因 |
| --- | --- |
| 读取器 256 与打印器 100 | 上游的策略限制，在所有环境中一致 |
| `NATIVE_STACK_HEADROOM`、引擎原生栈底线、"native stack exhausted while compiling Lisp" | 紧急保护：用于栈边界未知处，或作为防护 |
| 顶层展开计数器（128）及其空间检查 | 上游原有机制 |
| Windows 每 512 tick 轮询返回 | 分派上界（[Windows 优化构建的指令分派](/zh/porting/lisp-depth/optimized-dispatch)） |

## 回收器

没有新增的 Lisp 值保存在回收器可能遗漏的位置。步骤计数是 `usize`。转换接收 `&self`，不分配 Lisp 对象，也不运行 Lisp，因此内部不可能发生回收；它创建的 `FormObject` 与之前一样是有根句柄。编译在构建器保留未加根常量期间会暂停回收，因此编译内部完全不会运行回收；请求回收的 Lisp 宏展开器会被拒绝。区段属于原生栈，Romacs 的精确回收器从不扫描它，与求值器自身栈完全相同。没有移动任何 `REENTRY` 调用。

## 错误与展开清理

拒绝表现为 `Err`，像上游的拒绝一样逐层返回；每个 `Step` 在释放时恢复计数，包括 panic。半转换的形式通过循环释放。编译器现有错误路径（截断失败形式的代码、展开失败）保持不变。捕获拒绝后不会留下状态：下一次编译从零开始。

## 对应 commit

| Commit（未签名、未发布） | 文件数 | 主题 |
| --- | --- | --- |
| `bf7934c2e1eafff8eed6e1e4bf397af912460a86` | 8 | repr: Drop a form by a loop, whatever its depth |
| `0d89782531023ec494d94e117a880b7c0dc01789` | 共 17 | compile: Hold nesting to a count, the same on every stack |

---

<small>更多见：[上游 `eval_depth.rs`][evaldepth] `a1abcc8d` · [上游 `compile.rs`][compile] `a1abcc8d` · [`stacker`](https://crates.io/crates/stacker)</small>

[readermod]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/reader/mod.rs
[control]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/node/control.rs
[flow]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/expand/flow.rs
[repr]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/repr.rs
[evaldepth]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/eval_depth.rs
[compile]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/compile.rs
