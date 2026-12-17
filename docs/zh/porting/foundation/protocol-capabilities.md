# 协议能力边界

即使某个传输或监督器不在平台实现内，可移植记录类型仍然可以共享。

**可移植层。** `romacs-record` 帧格式、版本范围、请求身份、负载限制与数据模型保持平台无关。

**原生层。** 套接字创建、句柄或描述符传递、监督与端点发现，需要同一契约的原生实现。

```mermaid
flowchart LR
    Types[可移植记录与请求] --> Contract[服务契约]
    Contract --> Transport[原生传输能力]
    Contract --> Supervisor[原生监督能力]
    Transport --> Discovery[运行时发现]
    Supervisor --> Discovery
```

**诚实缺失。** Keeper 与远程数据类型不表示 keeper 或远程连接正在活动。可选能力在运行时发现，核心编辑器无需它们即可启动。

**不得伪造。** 缺失的描述符、连接或负责方，绝不能替换为伪造的成功值。

---

<small>更多见：[服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d` · [Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
