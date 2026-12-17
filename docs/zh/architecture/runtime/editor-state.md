# 编辑器状态

编辑器状态被刻意设计为可与求值分离。`romacs-store` 负责带版本的文本及相关元数据，`romacs-core` 负责执行轮、等待、权声明与纯编辑器类型。

| 状态 | 负责方 | 依赖求值器 |
| --- | --- | --- |
| 带版本文本与事务 | `romacs-store` | 否 |
| 标记、属性、覆盖层、撤销 | `romacs-store` | 否 |
| 执行轮、等待、缓冲区权声明 | `romacs-core` | 否 |
| Lisp 可见的缓冲区与命令 | `romacs-vm` | 是 |

**分离为何重要。**

- 无需运行 Lisp 即可测试存储行为。
- 状态变更规则与字体和渲染保持独立。
- 冻结输入可以跨越快照与工作虚拟机边界，而无需共享任意虚拟机对象。

```mermaid
flowchart LR
    Command[Lisp 命令] --> Claim[缓冲区写入权声明]
    Claim --> Transaction[存储事务]
    Transaction --> Version[新编辑器版本]
    Version --> Snapshot[归接收方所有的显示或工作输入]
```

命令通过权声明与事务路径修改文本；呈现层观察由此产生的版本，而不是命令的临时工作状态。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
