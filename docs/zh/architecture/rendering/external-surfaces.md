# 外部表面

外部表面允许另一个进程生成帧，同时不让它访问虚拟机内存或 Romacs 表面的内部所有权。

```mermaid
flowchart LR
    Producer[外部帧生产者] --> Wire[带版本的传输记录]
    Wire --> Import[资源导入与验证]
    Import --> Runtime[显示运行时]
    Runtime --> GPU[渲染器设备]
    Producer -. 生命周期与代次 .-> Import
```

**传输契约定义：**共享资源生命周期、生产者与消费者同步、设备兼容性、有界队列、故障恢复与流所有权。

**不直接绘制。** 生产者提供数据或可导入资源，由显示运行时负责组合进 Romacs。

**故障隔离。** 停滞的生产者不能阻塞主虚拟机。无效资源或已结束的代次会被拒绝并报告，不会留下被部分采用的帧。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
