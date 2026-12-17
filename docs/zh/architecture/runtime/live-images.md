# 启动与活动映像

活动映像让初始化后的 Lisp 与会话状态能够跨越受监督的重启。其契约不只是序列化对象，还涵盖固定映射、外部资源、原子替换与恢复。

```mermaid
flowchart LR
    World[已初始化的 Lisp 世界] --> Snapshot[世界快照]
    Session[缓冲区与会话状态] --> Image[原子会话映像]
    Snapshot --> Restore[受监督的恢复]
    Image --> Restore
    Restore --> Validate[地址与对象验证]
    Validate --> Resume[可恢复的会话]
    Validate --> Recovery[明确的恢复路径]
```

**快照内容必须有明确所有权。** 原生句柄与外部运行时不会仅因其标识符被序列化就重新变得有效。

**原子性规则。** 只有完整且有效的新映像存在后，才能替换旧映像。失败时，必须保留可用的旧映像，或提供明确的源码加载路径。

**恢复规则。** 恢复映像绝不能假装不可用的映射或资源语义已经成功。映像格式与宿主能力契约必须一致。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
