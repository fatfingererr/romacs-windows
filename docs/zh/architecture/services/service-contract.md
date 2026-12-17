# 服务契约

Romacs 服务是可选、有界、受监督且独立打包的组件。Lisp 仍是组合其结果的黏合层。

1. **发现：**命令在运行时发现活动端点或已配置程序。
2. **帧格式：**使用带版本的 `romacs-record` 或有界 NDJSON 交换数据；不兼容的协议范围按名称拒绝。
3. **错误：**故障携带请求身份、错误符号与消息，而不是无法解释的断连。
4. **监督：**用户管理、编辑器子进程、keeper 所有与一次性 stdio 生命周期均显式表达。
5. **顺序效果：**Lisp 在对应负责方上应用缓冲区、显示与选项变更。
6. **打包：**核心构建与启动不要求服务的外部运行时。

```mermaid
flowchart LR
    Discover[发现端点] --> Hello[协商协议与限制]
    Hello --> Request[带 ID 的请求]
    Request --> Reply[回复或结构化错误]
    Reply --> Owner[负责方应用效果]
```

服务不存在时，应在命令边界产生可处理的错误，而不是导致加载失败或削弱编辑器核心。

---

<small>更多见：[服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
