# AI 代理工具獨立性

AI 代理檢查點與記錄檔行為屬於原生 Romacs 程式碼，而不是 POSIX 命令列工具。

| 能力 | 原生契約 | 應避免的相依性 |
| --- | --- | --- |
| 檢查點 | 透過 Romacs 設施讀取、寫入與驗證狀態 | `sh` |
| 記錄檔查詢 | 解析並篩選結構化記錄 | `grep` |
| 處理程序控制 | 使用共用原生處理程序執行階段 | Shell 包裝程式 |
| 端點探索 | 驗證原生路徑、身分與 ACL | POSIX 路徑假設 |

**優勢。** 結構化實作跨主機保持錯誤行為、引號處理規則、路徑語意與可測試性。

**相容性規則。** 移除工具相依性不能改變檢查點格式、記錄檔查詢語意或使用者可見失敗行為。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
