# 傳輸與生命週期

傳輸選擇必須保持隱私、有上限的影格格式、非同步操作與世代語意。更換原生傳輸不能降低這些保證。

**必需的傳輸屬性：**

- 私有的同一使用者發現與存取控制；
- 協定版本與大小限制協商；
- 可取消的非同步 I/O 與有上限的等待；
- 顯式監督與端點清理；
- 重新連線行為，以及服務重新啟動後的新世代；
- 僅在協定定義的位置傳遞描述元或控制代碼。

```mermaid
stateDiagram-v2
    [*] --> Disconnected
    Disconnected --> Handshake: 發現端點
    Handshake --> Connected: 相容的 hello
    Handshake --> Failed: 不相容或未經授權
    Connected --> Reconnecting: 斷線或重新啟動
    Reconnecting --> Handshake: 新世代
    Connected --> Closed: 顯式關閉
    Failed --> Disconnected: 可處理錯誤
```

**世代規則。** 來自較早服務執行個體的控制代碼無效。用戶端必須協調狀態，不能假定新連線延續舊狀態。

---

<small>更多見：[服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
