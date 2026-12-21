# 有界栈增长

读取器与编译器递归使用显式栈增长机制，并在 Windows 原生栈预算下定义限制与故障行为。

<ArchifyDiagram name="porting-runtime-stack-growth" />

**不是固定大小变通方案。** 仅选择更大的初始栈，无法定义任意嵌套下的行为。

**不是无界增长。** 资源限制与 Lisp 可见故障路径都是契约的一部分。

**验证形态。** 深度嵌套的有效输入、无效输入、限制耗尽与清理，同时测试增长和返回路径。

**深入阅读。** [Lisp 嵌套深度](/zh/porting/lisp-depth/)记录完整研究：所有消耗原生栈的路径、GNU Emacs 与 Neomacs 的机制和测量结果对比，以及让任何线程和构建都得到相同答案的计数与增长设计。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
