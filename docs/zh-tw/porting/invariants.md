# Windows 移植不變條件

跨領域不變條件防止區域性原生捷徑削弱機器的其他部分。

- VM 保持獨立於算繪器、字型、影片與 webview 實作。
- Lisp 可見效果由其擁有者在循序邊界套用。
- 原生控制代碼具有顯式所有權、繼承與清理規則。
- 私有端點保持同一使用者存取控制與有上限的協定。
- 儲存操作保持身分、ACL、鎖、備份與失敗行為。
- 不受支援的選用設施報告缺失，而不是模擬成功。
- 不引入第二個非同步執行階段、處理程序啟動器或 AI 代理後端。
- 不使用未經身分驗證的 TCP 監聽器或具名管道替代私有服務契約。

```mermaid
flowchart TD
    Native[原生機制] --> Owner[相同擁有者]
    Native --> Security[相同安全保證]
    Native --> Failure[相同失敗語意]
    Owner --> Contract[保持 Romacs 契約]
    Security --> Contract
    Failure --> Contract
```

---

<small>更多見：[共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d` · [服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
