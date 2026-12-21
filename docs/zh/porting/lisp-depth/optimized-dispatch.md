# Windows 优化构建的指令分派

计数与增长设计约束的是代码运行*前*消耗的栈。代码运行*期间*消耗的栈，取决于线程化代码如何把控制权从一条指令交接给下一条，而这由优化器决定。开发测试通过在这里不能作为证据：只有优化程序的机器码才能证明。本页记录如何为 Windows 优化构建确立上界，以及它仍依赖哪些条件。

## 解释器如何交接

处理函数的类型是 `fn(engine, registers, instruction)`。它通过该指令处理函数槽位中的尾调用，交接给下一条指令。若编译为 `jmp`，处理函数的帧会在下一条指令运行前移除；若编译为 `call`，该帧会一直保留到运行返回。Windows 有两个重要事实：

- **Win64 用寄存器传递四个参数**，System V 则传递六个。处理函数若要把工作交给有五个或六个参数的辅助函数，在 Windows 上就必须使用 `call`。由一百万次这类调用组成的循环曾耗尽任何大小的栈（“Win64 尾调用泄漏栈”缺陷，只在优化构建中出现）。
- **下游修复（T-DIST-1），仅 Windows**：每次轮询都穿过所有保留帧返回驱动器（`lend.rs`、`after_poll`），由驱动器恢复指令；Windows 上每 `POLL_TICKS` = 512 tick 轮询一次（其他平台为 10,000）；原生调用也计为一个 tick（`native_tick`），因为它可能保留帧。

```rust
// threaded/lend.rs (downstream)
pub(super) const POLL_TICKS: i64 = if cfg!(windows) { 512 } else { 10_000 };

pub(super) fn native_tick(e: &mut Engine<'_>) {
    if cfg!(windows) { e.budget -= 1; }
}
```

## 读取机器码

优化程序采用仓库的 `release` 配置（thin LTO、16 个代码生成单元）、混合 C 运行时，并保留行表以解析名称。脚本用 `dumpbin /DISASM` 反汇编整个 `romacs-vm-gui.exe`，找出所有经由处理函数槽位的间接控制转移，将其分类为 `jmp` 或 `call`，测量每个函数序言（压栈和 `sub rsp`），再通过 Windows 的 `dbghelp`（`SymFromAddr`）从 PDB 解析地址名称。

| | 基线（v0.3.0 + Windows） | 候选版本 |
| --- | --- | --- |
| 读取的指令数 | 9,777,220 | 9,771,420 |
| 通过 `jmp` 交接 | 95 | 95 |
| 通过 `call` 交接 | 2，都在解释器之外（`piper::Reader::poll_available`、`std` `read_to_end`）：符合模式但属于另一种间接调用 | 同样 2 个 |
| 执行交接的解释器函数 | 77；最大帧 208 字节（`closures::enter_closure_slow`） | 77；相同 |
| 虽执行交接却被**调用**的解释器函数 | 2：`calls::enter_resolved` 由 `calls::resolve_entry` 调用（调用方帧 224 字节）；`closures::t2_enter_closure` 由 `continuation::t2_dispatch` 调用（160 字节） | **4**：上述两个，加上分别由 `calls::invoke_full`（112 字节）和 `calls::direct_generic`（96 字节）调用的 `calls::invoke_out` |

上游自己的机器码测试只允许基线中的这两个已知例外。经过最后一轮审核修复后重新构建的暂存树，结果与候选版本相同：95 次 `jmp` 交接、同样两个误匹配、同样四条保留帧的路径，最大帧为 224 字节。

**候选版本新增的两个调用。** 这项工作没有改动 `threaded/`。然而在候选版本的优化构建中，`invoke_full` 和 `direct_generic` 对 `invoke_out` 由基线的跳转变成了*调用*，尽管 `invoke_out` 自己的注释说明，把它放到行外正是为了让这些慢路径通过尾调用到达。已变更 crate 的 thin LTO 在无人编辑的代码中作出了不同选择。这正是机器码检查要捕获的脆弱性，而且在实践中确实出现了。

## 上界

1. **指令之间的每次普通交接都是 `jmp`**，如上所示：连续指令运行不会保留帧。
2. **只有被调用的路径会保留帧**（基线两条，候选版本四条）。每条路径随后都会进入 Lisp 帧或调用原生代码。进入帧消耗一个 tick（`closures.rs`、`continuation.rs`、`calls.rs` 中的 `budget -= 1`），Windows 上原生调用也消耗一个 tick（来自 `primitives.rs` 和 `trace.rs` 的 `native_tick`）：`invoke_out` 最终进入 `invoke`，后者再进入二者之一。最大保留帧仍为 224 字节。
3. **每 512 tick 轮询都会返回驱动器**，归还所有保留帧。
4. 因此，两次轮询之间原生栈最多保留 512 ×（224 + 8）字节，约 **116 KiB**。引擎启动时至少剩有 256 KiB（否则 `entry.rs` 的 `execute_entry` 会使用新的 2 MiB 区段），低于 128 KiB 时可恢复地拒绝（`depth_room`、`poll_resume`）：该上界可容纳在内，并约剩 12 KiB；即使超过，结果也会是 Lisp 错误，而不是崩溃。

## 长时间工作负载

| 工作负载 | 基线 | 候选版本 |
| --- | --- | --- |
| `loops.py`：22 种操作（算术、`cons`、`car`、`gethash`、`puthash`、`aref`、lambda 的 `funcall`、`defun` 调用、`concat`、`format`、`goto-char`、`let`、`setcar`、`condition-case`、`apply`、`accept-process-output`……），各循环 1,500,000 次 | 22/22 | 22/22 |
| `leaf.py`：46 种调用（原语、别名、带 advice 的函数、`string-match`、缓冲区编辑……），一个主体内 1,200 次 | 46/46 | 46/46 |
| 六种长工作负载期间，在编辑器窗口中按 `C-g`（紧密循环、调用、分配与回收、原生原语、重入 `eval`、深层形式） | 6/6 退出 | 6/6 退出 |

这些是原 Win64 缺陷仅在 release 构建中出现的复现；如果每次交接都为一条指令泄漏一个帧，它们就会因栈耗尽而失败。

## 状态：部分完成，以及如何补齐

在 Linux 上，上界由测试保证：上游的 [`threaded/dispatch_tests.rs`][dispatchtests] 在优化 `gate` 配置下，用 GNU `nm` 和 `objdump` 读取自己的测试二进制机器码；`every_dispatch_is_a_jump` 在暂存树上通过，常数原生栈调用测试（`register_tests`）也通过。

在 Windows 上，第 1 点是编译器的选择，只是对这些程序读取得到的结果，而不是语言保证：**Windows 上没有测试持续约束它**。如果以后的编译器把普通交接变成 `call`，一长串不含调用的形式就可能在下一个 tick 前耗尽栈。补救方法是把该测试移植到 Windows，像这里的脚本一样用 `dumpbin` 读取 PE、用 `dbghelp` 解析名称，使破坏第 1 点的构建在发布前失败。

---

<small>更多见：[上游 `threaded/`](https://github.com/romacs-org/romacs/tree/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/threaded) `a1abcc8d` · [上游 `dispatch_tests.rs`][dispatchtests] `a1abcc8d`</small>

[dispatchtests]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/threaded/dispatch_tests.rs
