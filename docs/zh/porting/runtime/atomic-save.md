# 原子保存与替换

保存是复合正确性操作，涉及内容、替换、ACL、流、备份、锁与恢复。

<ArchifyDiagram name="atomic-save" />

**元数据规则。** ACL 与备用流是文件操作的一部分。仅成功写入主流不能证明保存正确。

**锁规则。** 必须遵守共享与编辑器锁，而不是绕过。失败时应留下明确恢复路径与可处理错误。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
