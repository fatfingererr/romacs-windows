# 保守的编辑器锁

编辑器锁协调竞争写入者，其语义独立于操作系统共享模式。

<ArchifyDiagram name="porting-runtime-editor-locks" />

**创建与获取不同。** 编辑器验证所有权与身份，而不是把锁文件存在与否当作简单布尔值。

**竞争规则。** 不能仅为完成保存而绕过有效的竞争锁。用户应收到冲突信息与可用解决方式。

**过期锁规则。** 恢复需要证明记录的所有者不再拥有有效权声明。清理必须可审计，并避免删除其他写入者的状态。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
