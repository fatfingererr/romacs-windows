# 用挂起取代嵌套阻塞

挂起会把暂停的计算移出原生栈。宿主无需进入递归事件循环，就能调度另一个执行轮。

<ArchifyDiagram name="architecture-concurrency-parking" />

**完整的挂起契约包括：**来源身份、完成身份、取消、超时、退出行为，以及可见效果的明确负责方。

**过期完成结果不予应用。** 重启、来源替换或所有权变化，会使与较早等待关联的身份失效。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
