# 私有本地传输

通过 WinSock 使用 Windows `AF_UNIX`，是保持现有私有流套接字模型并接入共享完成项注册表的原生传输候选。

**传输要求：**

- 同用户端点与路由文件验证；
- 向共享完成项注册表进行非阻塞注册；
- 有界 NDJSON 或记录帧格式；
- 取消、EOF、断连与清理行为；
- 使用新服务代次重连。

```mermaid
flowchart LR
    Client[Romacs 客户端] --> AFUNIX[WinSock AF_UNIX]
    AFUNIX --> IOCP[共享完成项注册表]
    IOCP --> Service[本地代理服务]
    Service --> AFUNIX
```

**拒绝替代方案。** 未经身份验证的 TCP 监听器或命名管道重设计，不能仅凭声明就保持套接字契约。传输等价性必须通过隐私、帧格式、生命周期与故障行为证明。

---

<small>更多见：[服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
