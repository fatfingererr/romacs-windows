# 显示与渲染

呈现层消费不可变编辑器数据。本章跟随一帧从虚拟机到 GPU，再划分宿主特有与外部生产者的边界。

```mermaid
flowchart LR
    VM[主虚拟机] --> Protocol[显示协议]
    Protocol --> Input[归布局所有的输入]
    Input --> Layout[纯布局]
    Layout --> Scene[场景数据]
    Scene --> Runtime[显示运行时]
    Runtime --> GPU[wgpu 与 GPU 表面]
```

**阅读路径。**

1. [帧处理管线](/zh/architecture/rendering/frame-pipeline)
2. [组件边界](/zh/architecture/rendering/component-boundaries)
3. [宿主边界](/zh/architecture/rendering/host-boundary)
4. [外部表面](/zh/architecture/rendering/external-surfaces)
5. [故障与背压](/zh/architecture/rendering/failure-backpressure)

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
