# 服務範例

現有服務形式說明為何單一處理程序模型無法適合所有能力。

| 範例 | 獨立關注點 | 生命週期啟示 |
| --- | --- | --- |
| 瀏覽器輔助程式 | CEF 執行階段與外部影格產生 | 失敗與 VM 隔離 |
| AI 代理主機 | AI 代理執行框架監督與記錄檔協定 | 顯式連接與工作階段所有權 |
| Keeper | 保留的子處理程序與描述元 | 有意跨越編輯器重新啟動持久存在 |
| 單次轉換器 | 有上限的 stdin/stdout 轉換 | 結束狀態完成一次請求 |

```mermaid
flowchart TD
    Editor[編輯器] --> Child[編輯器子服務]
    Editor --> Keeper[Keeper]
    Keeper --> Persistent[被保留的服務]
    Editor --> OneShot[單次 stdio 處理程序]
    Editor --> External[使用者管理的服務]
```

**所有權必須宣告。** 編輯器子服務隨編輯器結束，被保留服務按設計存活，使用者管理的服務透過發現獲得，而不是由隱藏監督器啟動。

---

<small>更多見：[服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
