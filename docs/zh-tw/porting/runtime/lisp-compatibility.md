# Core Lisp 相容性

固定版本的 Windows README 記錄了精確的 Core Lisp 比較結果，而不是籠統宣稱普遍相容。

| commit `7335923d` 的證據 | 記錄結果 |
| --- | ---: |
| 與 Linux 參考一致的 Core Lisp 案例 | 2,532 |
| 比較案例總數 | 2,536 |
| 明確的資料轉換差異 | 4 |

```mermaid
pie showData
    title 已記錄的 Core Lisp 比較
    "一致案例" : 2532
    "明確的資料轉換差異" : 4
```

**解讀。** 4 個差異不算通過，也不隱藏在未命名排除項中。該結果只涉及已記錄的核心測試套件，不涵蓋所有套件、GUI 工作流程、服務、映像設施或外部呼叫路徑。

**靜態證據規則。** 與其他原始碼樹的任何比較，都必須攜帶自己的 commit 與測試記錄，不能繼承此表。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
