# 存活与停止通道

存活状态由实际持锁者身份确定；终止使用独立控制路径，而不是可能已阻塞的会话。

```mermaid
flowchart TD
    Lock[锁记录] --> Check{所有者进程与身份有效？}
    Check -->|否| Stale[过期锁恢复]
    Check -->|是| Live[活动持久宿主]
    Live --> Stop[独立停止连接]
    Stop --> Verify[确认进程与代次]
    Verify --> Terminate[终止并清理所有权]
```

**存活规则。** 锁文件存在本身不能证明进程存活。进程号复用需要身份检查，而不是向持有复用编号的任意进程发送信号。

**停止规则。** 主会话拥塞时，停止路径仍须可用。完成结果必须确认目标宿主与代次已结束，不能过早报告成功。

---

<small>更多见：[服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
