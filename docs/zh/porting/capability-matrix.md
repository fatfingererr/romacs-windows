# 不可变能力矩阵

此矩阵只描述 commit `7335923d8dc3a059f3932af448654afa9accf460` 所标识的 Windows 源码树。它是该树的快照，不是持续变化的状态页。

| 固定 commit 中的能力形态 | 文档化契约 |
| --- | --- |
| 原生编辑器 | `winit`、Vulkan 上的 `wgpu`、Windows 字体、CJK 回退、Microsoft IME、剪贴板与鼠标 |
| Lisp 运行时 | 共享求值器、回收器、读取器与编译器，读取器和编译器支持栈增长 |
| Core Lisp 证据 | 记录的 2,536 个案例中有 2,532 个与 Linux 参考一致；4 个数据转换案例仍是明确差异 |
| Tree-sitter | 语法链接进可执行文件，无需加载语法 DLL |
| 异步进程 | 原生进程使用 Romacs select、通道、过滤器与哨兵 |
| 代理宿主 | 通过标准输入与输出运行的编辑器子进程 `romacs-agent-host` |
| 活动映像 | 固定地址映射不在固定实现内；启动时从源码加载 Lisp |
| 工作虚拟机 | 隔离体启动使用的共享文件堆不在固定实现内 |
| 直接 C FFI | 存在 `libffi` 与受限 DLL 解析；外部调用测试套件不属于已记录的 Windows 证据 |
| Keeper、MCP 中继、委托、远程、浏览器 | 固定 README 未将其公开为 Windows 能力 |

**用法。** 通过各设计页阅读预期契约；此矩阵仅用于陈述固定实现。后续源码树需要新的 hash 与新的证据陈述。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
