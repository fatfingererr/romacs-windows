# 显示组件边界

每个显示 crate 都有范围狭窄的输入与输出。纯呈现组件中不存在求值器，是一项有意的架构特性。

| 组件 | 职责 | 禁止依赖 |
| --- | --- | --- |
| `romacs-display-protocol` | 虚拟机与显示交换数据 | 求值器或 GPU 策略 |
| `romacs-layout-input` | 归组件所有的快照输入 | 求值器 |
| `romacs-layout` | 纯布局处理 | 窗口系统事件 |
| `romacs-face` | 字体样式与主题解析 | 求值器 |
| `romacs-font` | 发现、塑形支持、度量 | 求值器 |
| `romacs-display-runtime` | 渲染线程与显示执行 | Lisp 对象变更 |
| `romacs-renderer-wgpu` | GPU 绘制 | 编辑器策略 |

**依赖方向。** 虚拟机与宿主代码依赖显示数据契约，纯显示组件不反向依赖虚拟机。因此，布局、字体样式、字体与正则表达式行为都能隔离测试。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
