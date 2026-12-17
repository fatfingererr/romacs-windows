# 图形宿主

图形宿主把原生 Windows 事件与表面连接到共享虚拟机和显示管线。本章各页分别说明窗口、文本输入、指针输入、保存与验证。

```mermaid
flowchart LR
    Window[winit 窗口] --> Host[Windows 宿主]
    IME[Microsoft IME] --> Host
    Clipboard[剪贴板与鼠标] --> Host
    Host --> VM[共享虚拟机命令]
    VM --> Snapshot[不可变帧]
    Snapshot --> GPU[wgpu 与 Vulkan]
    GPU --> Window
    VM --> Save[原生保存能力]
```

**阅读路径。**

1. [宿主集成契约](/zh/porting/gui/integration-contract)
2. [窗口与 GPU 宿主](/zh/porting/gui/window-gpu)
3. [字体与输入法](/zh/porting/gui/fonts-ime)
4. [剪贴板与指针输入](/zh/porting/gui/clipboard-pointer)
5. [保存集成](/zh/porting/gui/save-integration)
6. [GUI 设计约束](/zh/porting/gui/design-constraints)
7. [GUI 验证契约](/zh/porting/gui/verification-contract)
8. [分发边界](/zh/porting/gui/distribution-boundary)

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
