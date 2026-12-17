# 服务示例

现有服务形态说明为何单一进程模型无法适合所有能力。

| 示例 | 独立关注点 | 生命周期启示 |
| --- | --- | --- |
| 浏览器辅助程序 | CEF 运行时与外部帧生成 | 故障与虚拟机隔离 |
| 代理宿主 | 测试框架监督与日志协议 | 显式挂接与会话所有权 |
| Keeper | 保留的子进程与描述符 | 有意跨越编辑器重启持久存在 |
| 一次性转换器 | 有界 stdin/stdout 转换 | 退出状态完成一次请求 |

```mermaid
flowchart TD
    Editor[编辑器] --> Child[编辑器子服务]
    Editor --> Keeper[Keeper]
    Keeper --> Persistent[被保留的服务]
    Editor --> OneShot[一次性 stdio 进程]
    Editor --> External[用户管理的服务]
```

**所有权必须声明。** 编辑器子服务随编辑器结束，被保留服务按设计存活，用户管理的服务通过发现获得，而不是由隐藏监督器启动。

---

<small>更多见：[服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
