# 完成項目登錄

處理程序層級 I/O 完成埠登錄擁有原生註冊項目，並把完成項目轉換為經過世代檢查的 Romacs 事件。

```mermaid
sequenceDiagram
    participant R as 處理程序執行階段
    participant C as IOCP 登錄
    participant H as 原生控制代碼
    participant V as 主 VM
    R->>C: 以來源世代登錄控制代碼
    C->>H: 關聯原生完成項目
    H-->>C: 位元組、EOF 或錯誤
    C->>C: 驗證來源與世代
    C-->>V: 通道、篩選器或哨兵事件
    V->>V: 在擁有者邊界套用可見效果
```

**登錄職責**包括登錄生命週期、完成路由、取消、EOF、拒絕過期來源與清理。

**單一登錄。** 處理程序與相容的本機通訊端共用同一完成模型，而不是引入各自獨立的輪詢迴圈。

---

<small>更多見：[共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
