# 命令执行

可执行文件查找、shell 调用、批处理文件与空设备是不同案例，各有显式语义。

| 请求 | 执行规则 |
| --- | --- |
| 原生可执行文件 | 解析并启动，不注入 shell |
| `cmd` 内建命令 | 调用该语义所需的 shell |
| 批处理文件 | 使用 Windows 批处理执行契约 |
| 空设备 | 通过共享 `null-device` 抽象路由 |
| 开发命令 | 使用原生进程 API，不用 POSIX 包装器 |

**Shell 规则。** 只有请求行为需要时才使用 `cmd`，不把它当作通用启动器。`sh` 不是隐藏运行时依赖。

**参数规则。** 命令行引用与可执行文件解析由原生边界处理，而不是在 Lisp 中拼接含糊的命令字符串。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
