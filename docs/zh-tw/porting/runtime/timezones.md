# 時區語意

正確的時區行為區分歷史規則與未來 Windows 規則資料。目前 UTC 偏移無法同時表示兩者。

| 輸入 | 規則來源 | 用途 |
| --- | --- | --- |
| 歷史時間戳 | ICU 歷史轉換 | 保留過去的本機時間行為 |
| 未來時間戳 | 面向未來的 Windows 規則資料 | 套用平台未來的轉換規則 |
| 時區識別碼 | 標準化時區對應 | 避免顯示名稱歧義 |

```mermaid
flowchart LR
    Timestamp[時間戳與時區] --> Era{歷史或未來規則？}
    Era -->|歷史| ICU[ICU 規則歷史]
    Era -->|未來| Windows[Windows 未來規則]
    ICU --> Result[本機時間結果]
    Windows --> Result
```

**相容性規則。** 把時區轉換為目前偏移會丟棄轉換語意。因此，測試必須包含跨越轉換的日期，而不只檢查目前偏移。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
