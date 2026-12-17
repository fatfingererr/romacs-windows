# 源码与端点安全

来源与端点是具有身份和访问规则的能力，而不是经由虚拟机传递、未分类的路径字符串。

```mermaid
flowchart LR
    Input[来源或端点请求] --> Resolve[解析原生对象]
    Resolve --> SID[同用户 SID]
    SID --> ACL[显式 ACL]
    ACL --> Store[受保护文件或端点]
    Store --> VM[虚拟机能力边界]
```

**来源能力**标识异步生产者及其负责方。**端点能力**标识本地连接目标，并具有私有发现和有界协议行为。

**Windows 身份。** 用户 SID 与 ACL 定义访问权限，不使用 POSIX 模式位或合成 UID 替代。

**安全存储。** 状态文件与目录以显式所有权和访问规则创建。重新打开与未经授权主体案例，和创建一样属于同一安全契约。

---

<small>更多见：[共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d` · [服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
