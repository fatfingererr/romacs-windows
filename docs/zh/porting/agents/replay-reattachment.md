# 重放与重新挂接

重新挂接根据持久日志状态和新连接代次重建挂接，而不是假定先前客户端状态仍有效。

```mermaid
sequenceDiagram
    participant E as 编辑器挂接
    participant H as 持久宿主
    participant J as 日志
    E->>H: 携带代理身份挂接
    H->>H: 验证所有者与端点代次
    H->>J: 读取持久会话序列
    J-->>H: 事件与检查点
    H-->>E: 快照与有序重放
    E->>E: 协调 UI 并使旧句柄失效
    E->>H: 在挂接代次中开始请求
```

**重放规则。** 事件有序且可标识，使重建不会重复用户可见效果。

**协调规则。** 旧挂接句柄与进行中请求不会悄悄进入新代次。客户端区分持久会话状态与临时连接状态。

---

<small>更多见：[服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
