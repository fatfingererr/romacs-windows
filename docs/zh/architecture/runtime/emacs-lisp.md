# Emacs Lisp

Emacs Lisp 是命令、模式、策略与可扩展性的运行时语言。GNU Lisp 提供兼容性语料；Romacs Lisp 增加机器特有功能。

**Lisp 负责：**

- 命令定义及调用它们的键映射；
- 主模式与次要模式；
- 启动组合与用户选项；
- UI 行为与服务编排；
- 应在运行时保持可修改的集成。

```mermaid
flowchart LR
    GNU[GNU Lisp 兼容性来源] --> Loadup[Loadup]
    Romacs[Romacs 专用 Lisp] --> Loadup
    Init[用户初始化] --> Loadup
    Loadup --> Commands[命令与模式]
    Commands --> Primitives[原生虚拟机原语]
```

**兼容性规则。** GNU 是预期行为的来源，而不是内部架构的模板。有意为之的行为差异会在 `ledger/divergences/` 中留下具名记录，并在可观察边界添加兼容性测试。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [Lisp 树](https://github.com/romacs-org/romacs/tree/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/lisp) `d82d94c3`</small>
