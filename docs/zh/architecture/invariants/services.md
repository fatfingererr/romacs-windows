# 服务不变量

即使服务在 Lisp UI 边界紧密集成，它仍位于核心 Lisp 机器模拟器之外。

**可选且有界。** 没有服务时，核心仍可构建与启动。协议帧有限制，等待有截止时间，故障是数据。

**受监督。** 服务所有权属于用户管理、编辑器子进程、keeper 或一次性进程，不出现第二个隐藏监督器。

**独立。** 打包不会给 Romacs 增加外部运行时要求。服务拥有自己的运行时与状态。

**代次安全。** 重启创建新代次，使旧句柄失效，并要求重新协调状态。

<ArchifyDiagram name="architecture-invariants-services" />

---

<small>更多见：[服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
