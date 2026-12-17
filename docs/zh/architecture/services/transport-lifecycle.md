# 传输与生命周期

传输选择必须保持隐私、有界帧格式、异步操作与代次语义。更换原生传输不能降低这些保证。

**必需的传输属性：**

- 私有的同用户发现与访问控制；
- 协议版本与大小限制协商；
- 可取消的异步 I/O 与有界等待；
- 显式监督与端点清理；
- 重连行为，以及服务重启后的新代次；
- 仅在协议定义的位置传递描述符或句柄。

```mermaid
stateDiagram-v2
    [*] --> Disconnected
    Disconnected --> Handshake: 发现端点
    Handshake --> Connected: 兼容的 hello
    Handshake --> Failed: 不兼容或未经授权
    Connected --> Reconnecting: 断连或重启
    Reconnecting --> Handshake: 新代次
    Connected --> Closed: 显式关闭
    Failed --> Disconnected: 可处理错误
```

**代次规则。** 来自较早服务实例的句柄无效。客户端必须协调状态，不能假定新连接延续旧状态。

---

<small>更多见：[服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
