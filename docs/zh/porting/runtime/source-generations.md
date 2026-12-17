# 来源代次

带代次标签的来源身份，防止较早资源生命周期的迟到完成结果恢复较新的操作。

```mermaid
sequenceDiagram
    participant S as 来源注册表
    participant A as 等待 A
    participant B as 等待 B
    S->>A: 签发键（来源 X，代次 1）
    A->>S: 关闭或替换来源 X
    S->>B: 签发键（来源 X，代次 2）
    A-->>S: 代次 1 的迟到完成结果
    S-->>A: 作为过期结果拒绝
    B-->>S: 代次 2 的完成结果
    S-->>B: 交付给匹配的等待
```

**身份包含实例代次。** 重用的数字句柄或路径名不足以标识来源。

**生命周期覆盖。** 关闭、替换、取消与完成都查询同一注册表。过期事件按协议丢弃或报告，而不是应用到错误的负责方。

**运行时集成。** 原生完成注册接入现有 Romacs 等待模型；轮询不能替代来源身份。

---

<small>更多见：[共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
