# Core Lisp 兼容性

固定 Windows README 记录了精确的 Core Lisp 比较结果，而不是笼统宣称普遍兼容。

| commit `7335923d` 的证据 | 记录结果 |
| --- | ---: |
| 与 Linux 参考一致的 Core Lisp 案例 | 2,532 |
| 比较案例总数 | 2,536 |
| 明确的数据转换差异 | 4 |

```mermaid
pie showData
    title 已记录的 Core Lisp 比较
    "一致案例" : 2532
    "明确的数据转换差异" : 4
```

**解读。** 4 个差异不计为通过，也不隐藏在未命名排除项中。该结果只涉及已记录的核心测试套件，不涵盖所有软件包、GUI 工作流、服务、映像设施或外部调用路径。

**静态证据规则。** 与其他源码树的任何比较，都必须携带自己的 commit 与测试记录，不能继承此表。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
