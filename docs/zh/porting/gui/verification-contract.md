# GUI 验证契约

GUI 证据测试集成行为，不能把单个原语当作整个编辑器的证明。

| 证据层 | 必需案例 |
| --- | --- |
| 窗口与表面 | 创建、呈现、调整大小与恢复 |
| 文本与字体 | 拉丁、CJK、回退、度量与插入光标 |
| IME | 组合、提交、取消与命令边界 |
| 剪贴板与指针 | 数据解码、选择、坐标与命令 |
| 编辑 | 权声明、撤销、快照与显示一致性 |
| 保存 | ACL、锁、备份、替换与故障恢复 |
| 性能 | 响应迅速的输入与有界帧队列 |

**证据范围。** 每层都有自己的可观察结果。窗口打开不能证明输入正确，编辑场景也不能证明每项原生服务或发布构件。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [上游架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
