# 显示故障与背压

呈现故障不能演变为编辑器状态故障。背压应优先保证帧的新鲜度，而不是积累无限的过时绘制历史。

| 情况 | 必需响应 |
| --- | --- |
| 绘制前到达新快照 | 合并或丢弃已被取代的呈现工作 |
| 外部生产者停滞 | 保持虚拟机响应，并限制等待时间 |
| GPU 或表面错误 | 在宿主／显示边界报告，并尝试明确的恢复 |
| 资源代次结束 | 拒绝旧句柄并重新协调 |
| 队列接近上限 | 应用显式背压，而不是无限分配 |

```mermaid
flowchart TD
    New[新快照] --> Check{有旧绘制排队？}
    Check -->|是| Drop[丢弃被取代的工作]
    Check -->|否| Paint[准备绘制]
    Drop --> Paint
    Paint --> Result{表面有效？}
    Result -->|是| Present[呈现]
    Result -->|否| Recover[宿主恢复与错误事件]
```

编辑器始终是状态来源；恢复过程根据有效快照重建呈现，而不是要求渲染器修复编辑器数据。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
