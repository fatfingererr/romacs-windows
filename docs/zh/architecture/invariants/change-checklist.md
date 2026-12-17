# 架构变更检查清单

改变架构的补丁，应让审查者能从变更本身看出边界、证据与文档影响。

1. 找出受影响的所有权与依赖边界。
2. 指出允许该变更的契约或不变量。
3. 添加跨越边界测试行为的测试。
4. 说明原生机制，但不把它当作共享契约。
5. 记录 GNU 可见的有意差异。
6. 更新受影响的组件、仓库地图与服务契约文档。

```mermaid
flowchart LR
    Change[提议的变更] --> Boundary[边界说明]
    Boundary --> Tests[行为与故障测试]
    Tests --> Divergence[兼容性处置]
    Divergence --> Docs[契约文档]
    Docs --> Review[可审查的架构变更]
```

**完成标准。** 实现、测试与文档必须讲述同一个所有权故事。依靠绕过这些边界才能工作的功能并不完整。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
