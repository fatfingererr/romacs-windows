# 服务不变量

即使服务在 Lisp UI 边界紧密集成，它仍位于核心机器之外。

**可选且有界。** 没有服务时，核心仍可构建与启动。协议帧有限制，等待有截止时间，故障是数据。

**受监督。** 服务所有权属于用户管理、编辑器子进程、keeper 或一次性进程，不出现第二个隐藏监督器。

**独立。** 打包不会给 Romacs 增加外部运行时要求。服务拥有自己的运行时与状态。

**代次安全。** 重启创建新代次，使旧句柄失效，并要求重新协调状态。

```mermaid
flowchart TD
    Failure[服务故障或断连] --> Event[结构化错误或终止事件]
    Event --> Lisp[Lisp 负责方接收事件]
    Lisp --> User[用户可见且可处理的结果]
    Lisp --> Restart[显式重启决策]
    Restart --> Epoch[新代次与新句柄]
```

---

<small>更多见：[服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
