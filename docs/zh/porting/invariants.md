# Windows 移植不变量

跨领域不变量防止局部原生捷径削弱机器的其他部分。

- 虚拟机保持独立于渲染器、字体、视频与 webview 实现。
- Lisp 可见效果由其负责方在顺序边界应用。
- 原生句柄具有显式所有权、继承与清理规则。
- 私有端点保持同用户访问控制与有界协议。
- 保存操作保持身份、ACL、锁、备份与故障行为。
- 不受支持的可选设施报告缺失，而不是模拟成功。
- 不引入第二个异步运行时、进程启动器或代理后端。
- 不使用未经身份验证的 TCP 监听器或命名管道替代私有服务契约。

```mermaid
flowchart TD
    Native[原生机制] --> Owner[相同负责方]
    Native --> Security[相同安全保证]
    Native --> Failure[相同故障语义]
    Owner --> Contract[保持 Romacs 契约]
    Security --> Contract
    Failure --> Contract
```

---

<small>更多见：[共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d` · [服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
