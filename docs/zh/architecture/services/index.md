# 进程与服务边界

核心机器保持自包含。外部运行时与独立状态通过显式 C ABI 或进程边界集成，而不是成为隐藏的构建依赖。

```mermaid
flowchart TD
    Work[能力] --> Hot{热路径或直接访问虚拟机状态？}
    Hot -->|是| Rust[进程内 Rust]
    Hot -->|否| Policy{用户策略或组合？}
    Policy -->|是| Lisp[Emacs Lisp]
    Policy -->|否| Pure{简短、纯函数、稳定 C ABI？}
    Pure -->|是| FFI[libffi]
    Pure -->|否| Service[外部服务]
```

**阅读路径。**

1. [边界选择](/zh/architecture/services/boundary-selection)
2. [服务契约](/zh/architecture/services/service-contract)
3. [服务示例](/zh/architecture/services/examples)
4. [传输与生命周期](/zh/architecture/services/transport-lifecycle)

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
