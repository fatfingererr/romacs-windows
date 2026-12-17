# 服務不變條件

即使服務在 Lisp UI 邊界緊密整合，它仍位於核心機器之外。

**選用且有上限的。** 沒有服務時，核心仍可建置與啟動。協定影格有限制，等待有截止時間，失敗是資料。

**受監督。** 服務所有權屬於使用者管理、編輯器子處理程序、keeper 或單次處理程序，不出現第二個隱藏監督器。

**獨立。** 封裝不會給 Romacs 增加外部執行階段要求。服務擁有自己的執行階段與狀態。

**世代安全。** 重新啟動建立新世代，使舊控制代碼失效，並要求重新協調狀態。

```mermaid
flowchart TD
    Failure[服務失敗或斷線] --> Event[結構化錯誤或終止事件]
    Event --> Lisp[Lisp 擁有者接收事件]
    Lisp --> User[使用者可見且可處理的結果]
    Lisp --> Restart[顯式重新啟動決策]
    Restart --> Epoch[新世代與新控制代碼]
```

---

<small>更多見：[服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
