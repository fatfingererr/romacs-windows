# 显示与内容

显示与内容 crate 把编辑器数据转换为布局、场景、图像、文档与 GPU 输出，而不取得求值所有权。

| 领域 | 位置 |
| --- | --- |
| 虚拟机与显示交换 | `crates/romacs-display-protocol` |
| 自有输入与布局处理 | `crates/romacs-layout-input`、`crates/romacs-layout` |
| 字体样式、主题、字体 | `crates/romacs-face`、`crates/romacs-font` |
| 渲染线程、场景、GPU 绘制 | `crates/romacs-display-runtime`、`crates/romacs-scene`、`crates/romacs-renderer-wgpu` |
| 图像与 3D 模型 | `crates/romacs-imaging`、`crates/romacs-model` |
| 图标与标志 | `crates/romacs-icon-font`、`crates/romacs-logo` |
| PDF 引擎 | `crates/romacs-documents` |

**边界提醒。** 这张地图与依赖规则一致：协议与纯布局先于显示运行时和 GPU 绘制，而且这些组件都不负责 Lisp 求值。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
