# 原始碼與端點安全性

來源與端點是具有身分和存取規則的能力，而不是經由 VM 傳遞、未分類的路徑字串。

```mermaid
flowchart LR
    Input[來源或端點請求] --> Resolve[解析原生物件]
    Resolve --> SID[同一使用者 SID]
    SID --> ACL[顯式 ACL]
    ACL --> Store[受保護檔案或端點]
    Store --> VM[VM 能力邊界]
```

**來源能力**識別非同步產生者及其擁有者。**端點能力**識別本機連線目標，並具有私有探索和有上限的協定行為。

**Windows 身分。** 使用者 SID 與 ACL 定義存取權限，不使用 POSIX 模式位元或合成 UID 替代。

**安全儲存。** 狀態檔案與目錄以顯式所有權和存取規則建立。重新開啟與未經授權主體案例，和建立一樣屬於同一安全契約。

---

<small>更多見：[共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d` · [服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
