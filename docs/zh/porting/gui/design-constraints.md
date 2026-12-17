# GUI 设计约束

图形宿主与所有其他 Romacs 宿主一样，受同一架构约束。

- 终端前端不能替代图形 Lisp 机器。
- Windows 专用编辑器核心不能绕过共享命令与缓冲区权声明。
- 渲染器不能读取或修改活动 Lisp 对象。
- 合成输入捷径不能避开正常命令分派。
- IME 组合与 CJK 回退是文本正确性的一部分。
- ACL、锁、备份与流是保存正确性的一部分。
- GPU 与原生窗口错误留在求值器状态之外。

```mermaid
flowchart LR
    NativeEvent[原生事件] --> SharedCommand[共享命令]
    SharedCommand --> Claim[需要时取得写入权声明]
    Claim --> State[编辑器状态]
    State --> Snapshot[不可变快照]
    Snapshot --> NativeSurface[原生表面]
```

这个循环是唯一的编辑器路径；原生便利 API 不会创建绕过它的捷径。

---

<small>更多见：[共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d` · [Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
