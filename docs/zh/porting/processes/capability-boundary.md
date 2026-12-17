# 进程能力边界

进程运行时是代理与本地服务的基础，但它的存在不表示所有高层传输或生命周期模型都已具备。

```mermaid
flowchart TD
    Process[原生进程运行时] --> Stdio[编辑器子进程 stdio 宿主]
    Process --> Registry[共享完成项注册表]
    Registry --> Socket[原生本地套接字能力]
    Socket --> Relay[中继与委托契约]
    Process -. 不蕴含 .-> Keeper[持久所有权]
```

**独立契约。** 本地套接字访问、路由文件、服务代次、keeper 所有权与持久代理重新挂接，都需要各自的原生行为。

**静态基线。** 固定能力矩阵指出源码树公开的进程与代理形态，而不是从底层构建块推断它们。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
