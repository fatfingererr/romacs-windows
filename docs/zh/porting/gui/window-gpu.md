# 窗口与 GPU 宿主

`winit` 提供原生窗口与事件流，Vulkan 上的 `wgpu` 通过显示运行时呈现不可变场景。

<ArchifyDiagram name="porting-gui-window-gpu" />

**线程边界。** 渲染线程不访问活动 Lisp 对象，也不修改缓冲区。窗口系统与 GPU 错误由宿主和显示运行时处理。

**表面恢复。** 表面或设备恢复后，根据有效快照重建呈现；编辑器状态仍是权威来源。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
