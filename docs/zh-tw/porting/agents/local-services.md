# 本機服務整合

本機 AI 代理服務透過私有通訊端、路由檔、有上限的記錄與重新連線語意擴充完成項目和處理程序執行階段。

```mermaid
flowchart LR
    Editor[Romacs 用戶端] --> Route[已驗證路由檔]
    Route --> Socket[私有本機通訊端]
    Socket --> Registry[共用完成項目登錄]
    Registry --> Host[AI 代理主機或中繼]
    Host --> Epoch[連線世代]
    Epoch --> Editor
```

**整合要求。** 同一使用者端點探索、ACL 驗證、協定限制、取消、斷線事件、清理，以及重新啟動後的新世代。

**契約邊界。** 只有路由檔或通訊端實作，並不能提供持久所有權、重播或委派。這些能力各自需要獨立契約。

**基線區別。** 固定版本的 Windows README 記錄編輯器子處理程序 stdio 形式；本機服務設計不表示該基線之外已有實作。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
