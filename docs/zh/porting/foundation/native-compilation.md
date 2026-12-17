# 原生编译边界

原生编译适配源码构造与所有权类型，但不替换它们所实现的子系统。

**Tree-sitter 接口。** MSVC 不支持受影响接口使用的 C `[static N]` 参数语法。移除不受支持的标注，可以保留解析器 API 与链接语法的设计。

**描述符所有权。** `OwnedFd` 仍为 Unix 专用。Windows 句柄不能被声明为可与 Unix 描述符互换；所有权与传递使用适当的原生类型。

**等待抽象。** 临时等待类型不定义第二运行时。进程架构收敛到共享来源、通道、过滤器与哨兵契约。

```mermaid
flowchart TD
    Source[共享子系统源码] --> Syntax[可移植编译器语法]
    Source --> Ownership[原生所有权类型]
    Syntax --> Link[原生链接]
    Ownership --> Link
    Link --> Same[相同 Romacs 行为契约]
```

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
