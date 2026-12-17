# GUI 保存集成

图形保存命令把原生路径、身份、ACL、锁、备份与替换能力组合成一次编辑器操作。

```mermaid
flowchart TD
    Command[保存命令] --> Path[规范原生路径]
    Path --> Lock[检查编辑器与共享锁]
    Lock --> Write[写入并验证完整输出]
    Write --> Backup[保留所需备份]
    Backup --> Replace[处理 ACL 与流并替换]
    Replace --> Result{已提交？}
    Result -->|是| Snapshot[发布新编辑器与显示状态]
    Result -->|否| Error[报告故障与恢复状态]
```

**成功表示整个契约成功。** 只写入主流而缺少必需元数据或恢复行为，并不等价。

**用户可见故障。** 权限、共享、锁与替换故障应保持足够可区分性，以指导恢复。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
