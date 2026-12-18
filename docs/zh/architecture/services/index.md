# 进程与服务边界

核心 Lisp 机器模拟器保持自包含。外部运行时与独立状态通过显式 C ABI 或进程边界集成，而不是成为隐藏的构建依赖。

<ArchifyDiagram name="architecture-services-index" />

**阅读路径。**

1. [边界选择](/zh/architecture/services/boundary-selection)
2. [服务契约](/zh/architecture/services/service-contract)
3. [服务示例](/zh/architecture/services/examples)
4. [传输与生命周期](/zh/architecture/services/transport-lifecycle)

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
