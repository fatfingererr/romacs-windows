# 架构不变量

不变量让架构意图变得可执行。它们约束依赖、状态所有权、兼容性、原生代码与服务行为。

```mermaid
flowchart TD
    Dependencies[依赖规则] --> Ownership[所有权规则]
    Compatibility[兼容性规则] --> Ownership
    Ownership --> Native[原生代码规则]
    Ownership --> Services[服务规则]
    Native --> Checklist[变更检查清单]
    Services --> Checklist
```

**阅读路径。**

1. [依赖不变量](/zh/architecture/invariants/dependencies)
2. [所有权不变量](/zh/architecture/invariants/ownership)
3. [兼容性不变量](/zh/architecture/invariants/compatibility)
4. [原生代码不变量](/zh/architecture/invariants/native-code)
5. [服务不变量](/zh/architecture/invariants/services)
6. [变更检查清单](/zh/architecture/invariants/change-checklist)

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
