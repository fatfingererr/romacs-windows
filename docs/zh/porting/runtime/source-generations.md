# 来源代次

带代次标签的来源身份，防止较早资源生命周期的迟到完成结果恢复较新的操作。

<ArchifyDiagram name="porting-runtime-source-generations" />

**身份包含实例代次。** 重用的数字句柄或路径名不足以标识来源。

**生命周期覆盖。** 关闭、替换、取消与完成都查询同一注册表。过期事件按协议丢弃或报告，而不是应用到错误的负责方。

**运行时集成。** 原生完成注册接入现有 Romacs 等待模型；轮询不能替代来源身份。

---

<small>更多见：[共享架构](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
