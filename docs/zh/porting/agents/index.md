# 代理与本地服务

代理设计组合了进程所有权、有界协议、私有端点、日志、批准、重放与服务代次。每页隔离说明该契约的一部分。

```mermaid
flowchart TD
    Child[编辑器子进程 stdio 宿主] --> Session[会话与日志契约]
    Registry[共享完成项注册表] --> Transport[私有本地传输]
    Transport --> Relay[MCP 中继与委托]
    Session --> Persistent[持久宿主契约]
    Persistent --> Liveness[存活与停止通道]
    Persistent --> Replay[重放与重新挂接]
    Transport --> Security[生命周期与安全]
```

**阅读路径。**

1. [编辑器子代理宿主](/zh/porting/agents/editor-child-host)
2. [会话契约](/zh/porting/agents/session-contract)
3. [本地服务集成](/zh/porting/agents/local-services)
4. [私有本地传输](/zh/porting/agents/local-transport)
5. [中继与委托](/zh/porting/agents/relay-delegation)
6. [工具独立性](/zh/porting/agents/tool-independence)
7. [持久代理契约](/zh/porting/agents/persistent-contract)
8. [存活与停止通道](/zh/porting/agents/liveness-stop)
9. [端点布局](/zh/porting/agents/endpoint-layout)
10. [重放与重新挂接](/zh/porting/agents/replay-reattachment)
11. [代理生命周期与安全](/zh/porting/agents/lifecycle-security)

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
