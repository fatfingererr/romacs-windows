# 执行轮与等待

由宿主挂起的执行轮既保留顺序 Lisp 语义，又不会让 I/O 等待占用原生栈或阻塞无关的编辑器活动。

```mermaid
stateDiagram-v2
    [*] --> Ready
    Ready --> Running: 宿主调度执行轮
    Running --> Parked: 操作等待 I/O
    Parked --> Ready: 完成、取消或超时
    Running --> Publishing: 执行轮完成
    Publishing --> Ready: 不可变帧已发布
```

**运行中的执行轮**执行命令、到期的定时器与窗口变化钩子。可见变更在明确定义的边界发生于状态负责方。

**挂起的执行轮**保留可恢复的计算，无需递归进入宿主事件循环。完成结果带有足够身份信息，可在所有权变化后拒绝过期结果。

**必需行为。** 取消与退出必须能到达等待点，队列保持有界，并且只有结果仍对应相关编辑器状态时，负责方才应用它。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [宿主挂起](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm/src/park.rs) `d82d94c3`</small>
