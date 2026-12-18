# 重放与重新挂接

重新挂接根据持久日志状态和新连接代次重建挂接，而不是假定先前客户端状态仍有效。

<ArchifyDiagram name="porting-agents-replay-reattachment" />

**重放规则。** 事件有序且可标识，使重建不会重复用户可见效果。

**协调规则。** 旧挂接句柄与进行中请求不会悄悄进入新代次。客户端区分持久会话状态与临时连接状态。

---

<small>更多见：[服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
