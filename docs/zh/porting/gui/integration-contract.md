# 宿主集成契约

宿主把原生机制转换为共享编辑器与显示契约，而不是实现 Windows 专用编辑器核心。

| 原生输入或资源 | 共享目标 |
| --- | --- |
| 窗口与键盘事件 | 应用宿主与虚拟机命令循环 |
| IME 文本组合 | 文本组合与命令边界 |
| 剪贴板与指针事件 | 普通 Lisp 可见编辑器操作 |
| Windows 字体 | 字体发现、回退与布局 |
| 原生窗口表面 | 显示运行时与 `wgpu` |
| 文件操作 | 原生路径、ACL、锁、备份与替换能力 |

**所有权规则。** 宿主拥有原生事件与表面资源；虚拟机拥有 Lisp 可见状态；渲染线程拥有呈现执行。

**没有并行模型。** 原生输入不能通过私有路径修改缓冲区，绕过命令、权声明或快照。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
