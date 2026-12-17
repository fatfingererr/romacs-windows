# 本地服务集成

本地代理服务通过私有套接字、路由文件、有界记录与重连语义扩展完成项和进程运行时。

```mermaid
flowchart LR
    Editor[Romacs 客户端] --> Route[已验证路由文件]
    Route --> Socket[私有本地套接字]
    Socket --> Registry[共享完成项注册表]
    Registry --> Host[代理宿主或中继]
    Host --> Epoch[连接代次]
    Epoch --> Editor
```

**集成要求。** 同用户端点发现、ACL 验证、协议限制、取消、断连事件、清理，以及重启后的新代次。

**契约边界。** 只有路由文件或套接字实现，并不能提供持久所有权、重放或委托。这些能力组合各自独立的契约。

**基线区别。** 固定 Windows README 记录编辑器子进程 stdio 形态；本地服务设计不表示该基线之外已有实现。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
