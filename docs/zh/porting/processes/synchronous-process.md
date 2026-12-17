# 同步进程调用

`call-process` 等同步 API，基于与异步执行相同的原生进程语义和清理规则实现。

```mermaid
sequenceDiagram
    participant L as Lisp call-process
    participant P as 进程运行时
    participant C as 原生子进程
    L->>P: 程序、参数、输入与目标
    P->>C: 创建并运行原生进程
    C-->>P: 捕获的输出与退出状态
    P->>P: 排空输出并关闭句柄
    P-->>L: 文档化状态与目标效果
```

**没有第二后端。** 同步等待不能成为使用不同查找、继承、输出或错误语义的理由。

**完成规则。** API 只在所需进程与输出语义完成后返回。启动失败与非零退出必须能与成功区分。

**资源规则。** 所有原生句柄与子进程注册，都有正常返回和错误情况下的清理路径。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
