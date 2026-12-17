# 工作虚拟机

工作虚拟机基于冻结输入运行纯函数式、CPU 密集型的 Elisp。它们通过消息与所属虚拟机交换数据，而不共享可变 Lisp 对象。

```mermaid
sequenceDiagram
    participant M as 主虚拟机
    participant F as 冻结快照
    participant W as 工作虚拟机
    M->>F: 冻结输入与版本
    F->>W: 开始纯计算
    W->>W: 解析、搜索或转换
    W-->>M: 携带结果与版本的消息
    M->>M: 拒绝过期结果，或在所有者边界应用
```

**适合的工作**包括解析、搜索、同步，以及输入可冻结、输出为数据的转换。

**不适合的工作**包括任意修改活动缓冲区或直接访问宿主资源。这些操作应由所属虚拟机或外部服务执行。

**新鲜度规则。** 结果与输入版本关联。较新的编辑会使旧结果过期，而不允许后台计算覆盖这些编辑。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
