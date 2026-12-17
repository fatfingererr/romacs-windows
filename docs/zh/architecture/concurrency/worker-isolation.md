# 工作线程隔离

隔离把后台计算转换为基于冻结数据的显式请求与响应。

**输入契约：**冻结快照、版本或身份，以及纯计算。

**输出契约：**包含结果及其推导来源身份的消息。

```mermaid
flowchart LR
    Request[带版本的冻结请求] --> Worker[工作虚拟机]
    Worker --> Result[带版本的结果]
    Result --> Check{仍匹配所有者状态？}
    Check -->|是| Apply[在顺序边界应用]
    Check -->|否| Discard[作为过期结果丢弃]
```

**没有隐藏写入。** 工作虚拟机不能修改活动缓冲区或任意 Lisp 对象。主负责方决定是否以及如何应用结果。

这个模型让取消与过期结果行为显式可见，而不是依靠时序碰运气来保证正确性。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
