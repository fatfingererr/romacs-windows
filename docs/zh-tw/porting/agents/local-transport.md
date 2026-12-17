# 私有本機傳輸

透過 WinSock 使用 Windows `AF_UNIX`，是保持現有私有資料流通訊端模型並接入共用完成項目登錄的原生傳輸候選。

**傳輸要求：**

- 同一使用者端點與路由檔驗證；
- 向共用完成項目登錄進行非阻塞登錄；
- 有上限的 NDJSON 或記錄影格格式；
- 取消、EOF、斷線與清理行為；
- 使用新服務世代重新連線。

```mermaid
flowchart LR
    Client[Romacs 用戶端] --> AFUNIX[WinSock AF_UNIX]
    AFUNIX --> IOCP[共用完成項目登錄]
    IOCP --> Service[本機 AI 代理服務]
    Service --> AFUNIX
```

**排除的替代方案。** 未經身分驗證的 TCP 監聽器或具名管道重新設計，不能僅憑宣告就保持通訊端契約。傳輸等價性必須透過隱私、影格格式、生命週期與失敗行為證明。

---

<small>更多見：[服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
