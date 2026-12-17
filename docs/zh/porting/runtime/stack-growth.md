# 有界栈增长

读取器与编译器递归使用显式栈增长机制，并在 Windows 原生栈预算下定义限制与故障行为。

```mermaid
flowchart TD
    Enter[嵌套读取器或编译器调用] --> Check{剩余栈预算足够？}
    Check -->|是| Continue[继续在原生栈执行]
    Check -->|否| Grow[在配置上限内增长]
    Grow --> Continue
    Grow --> Limit{超过上限？}
    Limit -->|是| Error[明确错误，而非内存损坏]
    Continue --> Return[展开并恢复执行状态]
```

**不是固定大小变通方案。** 仅选择更大的初始栈，无法定义任意嵌套下的行为。

**不是无界增长。** 资源限制与 Lisp 可见故障路径都是契约的一部分。

**验证形态。** 深度嵌套的有效输入、无效输入、限制耗尽与清理，同时测试增长和返回路径。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
