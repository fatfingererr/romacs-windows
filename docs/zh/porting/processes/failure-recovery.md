# 进程故障与恢复

进程正确性也包括执行未产生普通输出的路径。

| 案例 | 必需证据 |
| --- | --- |
| 正常输出 | 字节通过正确通道到达 |
| 分割或大型输出 | 帧格式与背压保持正确 |
| EOF 与退出 | 缓冲输出、状态与哨兵按顺序完成 |
| 启动失败 | 可处理错误与完整清理 |
| 非零退出 | 保留状态，不报告虚假成功 |
| 取消 | 等待结束，原生所有权得到处理 |
| 父进程关闭 | 子进程与句柄行为遵守声明的所有权 |
| 过期完成项 | 旧代次不能恢复新等待 |

**回归范围。** 原生进程变更也要测试参考平台上的共享行为，因为两种原生机制之上是相同的 Lisp 契约。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [上游架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
