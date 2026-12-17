# 依赖不变量

允许的依赖应指向契约与纯组件。纯组件绝不能取得对应用宿主的反向依赖。

**虚拟机依赖。** `romacs-vm` 通过 `romacs-display-protocol`、来自 `romacs-layout-input` 的自有输入及宿主 trait 使用显示功能。它不依赖任何渲染器、布局引擎、字体、视频或 webview crate。

**纯组件。** 显示协议、布局输入、布局、字体样式、字体、模型与正则表达式都不含求值器。存储与核心让编辑器状态和执行轮原语独立于求值与呈现。

```mermaid
flowchart LR
    VM[虚拟机] --> Protocol[显示协议]
    VM --> HostTraits[宿主 trait]
    Host[应用宿主] --> Protocol
    Host --> Layout[纯布局]
    Layout --> Scene[场景与渲染器契约]
    Protocol -. 无求值器 .-> Layout
```

**审查判据。** 只有当依赖方本来就负责该依赖所代表的关注点时，新依赖才可接受。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
