# 启动与活动映像

活动映像让初始化后的 Lisp 与会话状态能够跨越受监督的重启。其契约不只是序列化对象，还涵盖固定映射、外部资源、原子替换与恢复。

<ArchifyDiagram name="architecture-runtime-live-images" />

**快照内容必须有明确所有权。** 原生句柄与外部运行时不会仅因其标识符被序列化就重新变得有效。

**原子性规则。** 只有完整且有效的新映像存在后，才能替换旧映像。失败时，必须保留可用的旧映像，或提供明确的源码加载路径。

**恢复规则。** 恢复映像绝不能假装不可用的映射或资源语义已经成功。映像格式与宿主能力契约必须一致。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
