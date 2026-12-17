# 仓库地图

仓库地图把架构职责连接到源码位置。每页聚焦源码树的一部分，让变更能从真正的负责方开始。

```mermaid
flowchart TD
    Core[核心应用与编辑器] --> Display[显示与内容]
    Core --> Execution[执行与集成]
    Display --> Tests[测试与治理]
    Execution --> Tests
    Tests --> Top[顶层契约]
    Top --> Docs[文档分支]
```

**阅读路径。**

- [核心应用与编辑器](/zh/architecture/repository-map/core)
- [显示与内容](/zh/architecture/repository-map/display)
- [执行与集成](/zh/architecture/repository-map/execution)
- [测试与治理](/zh/architecture/repository-map/tests-governance)
- [顶层结构](/zh/architecture/repository-map/top-level)
- [文档分支](/zh/architecture/repository-map/docs-branch)

本章所有源码链接都固定到不可变 commit，而不是分支名称。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
