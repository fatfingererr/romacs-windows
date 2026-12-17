# 原生构建环境

构建使用现有 Rust 工作区与 MSVC 原生依赖图，同时把构建工具和运行时依赖分开。

| 依赖类别 | 作用 | 运行时结果 |
| --- | --- | --- |
| MSVC 与 Windows SDK | 编译原生 C、C++ 与 Rust 目标 | 原生 Windows 二进制 |
| Rust 工具链 | 构建固定工作区 | 无语言运行时垫片 |
| 原生库 | 提供分配器、字体、FFI 与解析设施 | 显式原生依赖 |
| 构建工具 | 执行 configure 或辅助构建步骤 | 绝不构成 POSIX 运行时要求 |

**来源规则。** 依赖来源、目标三元组、编译器与配置必须可审计。用于执行原生库构建脚本的 shell，不会因此成为编辑器必需的 shell。

**架构规则。** 构建便利性不能成为替换 Romacs 子系统或引入第二运行时的理由。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
