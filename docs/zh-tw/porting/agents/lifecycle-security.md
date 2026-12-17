# AI 代理生命週期與安全性

AI 代理生命週期與安全性屬於同一項契約：端點隱私、擁有者身分、有上限的記錄與安全的世代清理相互依賴。

- 使用單一原生處理程序與完成項目登錄。
- 顯式宣告編輯器子處理程序或持久化所有權。
- 要求同一使用者端點與路由檔驗證。
- 採用有大小上限的記錄與結構化錯誤。
- 讓聊天、核准、記錄檔、重播與委派語意可觀察。
- 定義清理、重新連線、世代與過期結果行為。
- 不得讓停止、連線、重播或處理程序建立回報不實成功。
- 把 POSIX 相容層與未經身分驗證的替代傳輸排除在設計之外。

```mermaid
flowchart LR
    Identity[擁有者身分] --> Endpoint[私有端點]
    Endpoint --> Protocol[有上限的協定]
    Protocol --> Epoch[連線世代]
    Epoch --> Lifecycle[停止、清理與重播]
    Lifecycle --> Identity
```

**基線參照。** 不可變能力矩陣把已記錄的 Windows 實作與本章的額外設計契約分開。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
