# 執行階段一致性

執行階段一致性依據參考平台上的相同契約，比較垃圾回收、求值、讀取、編譯與原始函式行為。

| 層級 | 一致性關注點 |
| --- | --- |
| 物件記憶體 | 根參照、物件生命週期與回收 |
| 讀取器 | Lisp 資料構造與巢狀行為 |
| 求值器 | 循序語意、特殊形式與條件 |
| 編譯器 | 等價形式與有上限的原生執行 |
| 原始函式 | 回傳值、狀態變更與錯誤行為 |
| 載入路徑 | 相同 Lisp 定義與初始化順序 |

**方法。** 透過共用測試比較可觀察行為，而不是比較內部實作細節。只要 Lisp 可見結果等價，Windows 機制可以不同。

**失敗覆蓋。** 深度輸入、資源耗盡、無效資料與清理路徑，與成功求值一樣屬於一致性證據。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [上游架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
