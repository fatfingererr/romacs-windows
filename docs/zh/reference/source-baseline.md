# 不可变源码基线

设计引用指向完整的 Git commit hash。由此生成的 GitHub permalink 标识确切文件与树，而不是可变的分支内容。

| 来源 | Commit | 在本指南中的用途 |
| --- | --- | --- |
| Windows 下游仓库 | [`7335923d8dc3a059f3932af448654afa9accf460`](https://github.com/fatfingererr/romacs-windows/commit/7335923d8dc3a059f3932af448654afa9accf460) | Windows README、共享架构与服务契约 |
| 上游 Romacs | [`d82d94c377c90f641ef8d65ccf5aee1ad1c421ac`](https://github.com/romacs-org/romacs/commit/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac) | 共享架构与仓库职责划分 |

**Permalink 形式。**

```text
https://github.com/OWNER/REPOSITORY/blob/FULL_COMMIT/PATH
https://github.com/OWNER/REPOSITORY/tree/FULL_COMMIT/DIRECTORY
```

**引用规则。**

- permalink URL 使用完整 hash；页尾引用仅显示前八位。
- 区分设计契约与固定源码树已实现该契约的证据。
- 使用不可变源码证据，而不是过程元数据或可变分支。
- 通过这些 URL 阅读源码文件，无需把源码分支提取到文档工作区。

---

<small>更多见：[Windows README](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [上游架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
