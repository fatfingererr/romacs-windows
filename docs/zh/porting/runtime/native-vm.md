# 原生虚拟机求值

Windows 应用链接真正的 Romacs 读取器、求值器、回收器、原语与 Lisp 加载路径。批量与图形入口共享同一个虚拟机实现。

```mermaid
flowchart LR
    Host[Windows 应用宿主] --> Load[共享 Lisp 加载路径]
    Load --> Reader[共享读取器]
    Reader --> Eval[共享求值器与编译器]
    Eval --> GC[共享对象内存与回收器]
    Eval --> Prims[原生原语]
    Prims --> Windows[Windows 能力边界]
```

**不是演示语言。** 小型求值器或宿主侧脚本不能替代 Emacs Lisp 兼容性。

**原生集成边界。** 平台特有代码提供路径、文件、进程、显示与安全机制；求值器与 Lisp 可见语义保持共享。

**证据递进。** 链接、首次求值、loadup、原语行为与集成编辑是独立证据层；某一层成功不自动证明下一层。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
