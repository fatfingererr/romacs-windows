# 主要交互路径

一次输入会跨越三个所有权领域：宿主调度工作，虚拟机修改编辑器状态，显示层消费不可变结果。

```mermaid
sequenceDiagram
    participant H as 应用宿主
    participant V as 主虚拟机
    participant S as 编辑器存储
    participant L as 布局
    participant R as 渲染线程
    H->>V: 开始一个由宿主挂起的执行轮
    V->>V: 运行命令、定时器与钩子
    V->>S: 在缓冲区写入权声明下编辑
    V-->>H: 在异步等待处挂起，或完成执行
    V->>L: 发布不可变帧输入
    L->>R: 场景与绘制数据
    R->>H: 呈现 GPU 表面
```

**状态变化止于快照。** 布局与渲染不能回调以修改缓冲区。因此，缓慢的绘制只会延迟呈现，不会重写编辑器历史。

**等待必须显式表达。** 未完成的 I/O 操作会在原生栈之外挂起执行轮。宿主可以调度无关工作，无需在命令内部嵌套第二个事件循环。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
