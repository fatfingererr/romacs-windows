# 系统分层

每一层负责不同类型的决策。依赖应指向范围狭窄的契约，而不是让应用宿主成为无所不包的集成点。

| 层级 | 负责 | 不负责 |
| --- | --- | --- |
| 应用宿主 | 原生事件、启动、批量执行、定时器、绘制调度 | Lisp 求值或编辑器策略 |
| Lisp 机器 | 对象、GC、读取器、求值器、编译器、原语、命令循环 | GPU 或窗口系统实现 |
| 编辑器状态 | 文本、标记、属性、覆盖层、撤销、事务、权声明 | 求值或呈现 |
| 显示契约 | 不可变帧数据与归其所有的布局输入 | 渲染策略 |
| 呈现 | 字体样式、字体、布局、场景、GPU 绘制 | Lisp 可见的状态变更 |
| Lisp | 命令、模式、键映射、UI 组合、用户策略 | 原生对象内存实现 |
| 服务 | 外部运行时与独立生命周期 | 直接访问虚拟机内存 |

```mermaid
flowchart BT
    Contracts[纯数据与协议 crate] --> VM[虚拟机]
    Contracts --> Store[编辑器状态]
    Contracts --> Display[呈现]
    Lisp[Lisp 策略] --> VM
    VM --> Host[宿主 trait]
    Display --> Host
```

**关键规则。** 纯组件无需构造虚拟机即可测试，虚拟机也无需构造渲染器即可测试。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
