# 时区语义

正确的时区行为区分历史规则与未来 Windows 规则数据。当前 UTC 偏移无法同时表示两者。

| 输入 | 规则来源 | 用途 |
| --- | --- | --- |
| 历史时间戳 | ICU 历史转换 | 保留过去的本地时间行为 |
| 未来时间戳 | 面向未来的 Windows 规则数据 | 应用平台的未来转换 |
| 时区标识符 | 规范时区映射 | 避免显示名称歧义 |

```mermaid
flowchart LR
    Timestamp[时间戳与时区] --> Era{历史或未来规则？}
    Era -->|历史| ICU[ICU 规则历史]
    Era -->|未来| Windows[Windows 未来规则]
    ICU --> Result[本地时间结果]
    Windows --> Result
```

**兼容性规则。** 把时区转换为当前偏移会丢弃转换语义。因此，测试必须包含跨越转换的日期，而不只检查当前偏移。

---

<small>更多见：[Windows 设计基线](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
