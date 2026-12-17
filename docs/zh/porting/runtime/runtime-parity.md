# 运行时一致性

运行时一致性依据参考平台上的相同契约，比较垃圾回收、求值、读取、编译与原语行为。

| 层级 | 一致性关注点 |
| --- | --- |
| 对象内存 | 根引用、对象生命周期与回收 |
| 读取器 | Lisp 数据构造与嵌套行为 |
| 求值器 | 顺序语义、特殊形式与条件 |
| 编译器 | 等价形式与有界原生执行 |
| 原语 | 返回值、状态变更与错误行为 |
| 加载路径 | 相同 Lisp 定义与初始化顺序 |

**方法。** 通过共享测试比较可观察行为，而不是比较内部实现细节。只要 Lisp 可见结果等价，Windows 机制可以不同。

**故障覆盖。** 深度输入、资源耗尽、无效数据与清理路径，与成功求值一样属于一致性证据。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [上游架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
