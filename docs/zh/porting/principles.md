# 移植原则

移植在替换平台机制的同时，保留 Romacs Lisp 机器模拟器及其可观察契约。目标不是创造一个带 Windows 特有行为的第二编辑器。

| 原则 | 设计含义 |
| --- | --- |
| Romacs 优先 | 让求值器、编辑器、显示、进程与服务语义与共享 Lisp 机器模拟器保持一致 |
| Rust 优先 | 把原生机制放在现有 Rust 所有权边界内 |
| 原生 Windows 优先 | 直接使用 Windows 路径、SID、ACL、文件、内存、进程与 I/O 设施 |
| 极简优先 | 添加满足现有契约所需的最小能力 |

**运行时独立。** 运行中的编辑器不需要 WSL、MSYS2 或 Cygwin。构建工具与运行时兼容层属于不同的依赖类别。

**语义独立。** 原生替换不允许隐藏更换分配器、削弱安全、引入第二套进程模型或返回虚假成功。

**Lisp 稳定。** 平台检查应位于原生能力之下，避免模式与命令积累独立的 Windows 策略。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
