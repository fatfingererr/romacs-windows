# 显示宿主边界

应用宿主把原生事件与表面转换为共享契约。平台细节终止于这条边界，而不是形成第二套编辑器模型。

```mermaid
flowchart LR
    Events[原生窗口与输入事件] --> Translate[宿主转换]
    Translate --> Commands[共享虚拟机命令路径]
    Surface[原生窗口表面] --> Runtime[显示运行时]
    Runtime --> Snapshot[共享帧契约]
    Snapshot --> Surface
```

**输入侧。** 键盘、文本组合、剪贴板与指针事件转换为普通虚拟机命令或编辑器操作。

**输出侧。** 宿主拥有原生表面，并把它连接到显示运行时。字体、GPU 选择与窗口行为留在求值器之外。

**可移植性规则。** 原生机制可以改变事件表示或表面所有权，但不能改变缓冲区权声明、Lisp 可见命令或快照不可变性。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
