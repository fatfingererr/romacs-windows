# 原生决策规则

每项平台适配都可以这样评估：从共享契约追踪到原生机制，再追踪回可观察行为。

```mermaid
flowchart LR
    Contract[共享 Romacs 契约] --> Mechanism{原生机制能保持契约？}
    Mechanism -->|是| Implement[在现有边界后实现]
    Mechanism -->|否| Optional{能力可以保持可选？}
    Optional -->|是| Absent[报告可处理的缺失]
    Optional -->|否| ContractChange[显式契约级设计审查]
    Implement --> Verify[行为与故障证据]
    Absent --> Verify
```

**可接受结果。** 实现等价语义；诚实报告可选能力缺失；或有意修改共享契约。

**不可接受结果。** 悄悄削弱语义、隐藏模拟、为方便而引入并行运行时，或未产生请求效果却报告成功。

**证据规则。** 测试包括正向行为，以及拒绝、取消、清理、安全与恢复。仅有编译结果不能证明语义正确。

---

<small>更多见：[共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d` · [服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
