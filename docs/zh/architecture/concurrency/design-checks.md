# 并发设计检查

只有明确写下所有权、身份与故障行为，并发设计才可审查。

1. 指出每个可变输入与输出的负责方。
2. 定义跨越每个边界的快照、消息或协议。
3. 规定取消、超时、退出与过期结果行为。
4. 设置队列上限与背压策略。
5. 定义线程或进程故障的传播方式。
6. 把共享契约与实现它的原生机制分开。
7. 同时测试成功完成，以及迟到或无效工作的拒绝。

```mermaid
flowchart LR
    Owner[负责方] --> Protocol[有界协议]
    Protocol --> Identity[请求与来源身份]
    Identity --> Limits[超时与队列上限]
    Limits --> Failure[故障与取消]
    Failure --> Apply[顺序负责方决策]
```

缺少任何一项答案都是设计缺口，而不是可以留到负载下再发现的实现细节。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
