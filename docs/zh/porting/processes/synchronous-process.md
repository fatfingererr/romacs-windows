# 同步进程调用

`call-process` 等同步 API，基于与异步执行相同的原生进程语义和清理规则实现。

<ArchifyDiagram name="porting-processes-synchronous-process" />

**没有第二后端。** 同步等待不能成为使用不同查找、继承、输出或错误语义的理由。

**完成规则。** API 只在所需进程与输出语义完成后返回。启动失败与非零退出必须能与成功区分。

**资源规则。** 所有原生句柄与子进程注册，都有正常返回和错误情况下的清理路径。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
