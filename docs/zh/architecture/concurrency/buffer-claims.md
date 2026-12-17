# 缓冲区写入权声明

每个缓冲区的写入权声明将单个缓冲区的变更串行化，同时不会把整个编辑器变成一个全局加锁资源。

```mermaid
flowchart LR
    A[命令 A] --> CA[声明缓冲区 A 写入权]
    B[命令 B] --> CB[声明缓冲区 B 写入权]
    CA --> TA[事务 A]
    CB --> TB[事务 B]
    TA --> SA[快照版本 A]
    TB --> SB[快照版本 B]
```

**权声明范围狭窄。** 命令只持有修改所需的权声明，并在明确边界释放。不能跨越无界等待持有权声明。

**多资源事务需要顺序。** 获取顺序、完成顺序与快照可见性共同防止锁顺序循环和部分应用状态。

**独立缓冲区保持独立。** 编辑缓冲区 A 时，不应仅因此就要求排除缓冲区 B 的工作。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [缓冲区权声明](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-core/src/claims.rs) `d82d94c3`</small>
