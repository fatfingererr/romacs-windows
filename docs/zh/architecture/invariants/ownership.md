# 所有权不变量

每个可变资源都有负责方，每个跨界效果都有明确的应用位置。

- Lisp 可见的变更在顺序边界发生于状态负责方。
- 修改缓冲区需要对应的写入权声明。
- 渲染消费不可变快照，不修改编辑器状态。
- 工作虚拟机接收冻结输入并返回消息。
- 外部服务拥有自己的运行时，绝不访问虚拟机内存或 Lisp 对象。
- 异步请求必须定义取消、超时、过期结果与故障行为。

```mermaid
flowchart LR
    Mutation[请求的效果] --> Owner{正确的负责方？}
    Owner -->|否| Reject[拒绝或改道]
    Owner -->|是| Claim[取得所需权声明或身份]
    Claim --> Boundary[在干净边界应用]
    Boundary --> Publish[发布不可变结果]
```

**没有隐藏所有者。** 渲染器、工作虚拟机或服务不会仅因直接访问更方便，就成为编辑器状态的所有者。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
