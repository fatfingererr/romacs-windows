# 代理工具独立性

代理检查点与日志行为属于原生 Romacs 代码，而不是 POSIX 命令行工具。

| 能力 | 原生契约 | 避免的依赖 |
| --- | --- | --- |
| 检查点 | 通过 Romacs 设施读取、写入与验证状态 | `sh` |
| 日志查询 | 解析并过滤结构化记录 | `grep` |
| 进程控制 | 使用共享原生进程运行时 | Shell 包装器 |
| 端点发现 | 验证原生路径、身份与 ACL | POSIX 路径假设 |

**优势。** 结构化实现跨宿主保持错误行为、引用规则、路径语义与可测试性。

**兼容性规则。** 移除工具依赖不能改变检查点格式、日志查询语义或用户可见故障行为。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服务契约](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
