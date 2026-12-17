# 來源世代

帶世代標籤的來源身分，防止較早資源生命週期的遲到完成結果恢復較新的操作。

```mermaid
sequenceDiagram
    participant S as 來源登錄
    participant A as 等待 A
    participant B as 等待 B
    S->>A: 簽發鍵（來源 X，世代 1）
    A->>S: 關閉或取代來源 X
    S->>B: 簽發鍵（來源 X，世代 2）
    A-->>S: 世代 1 的遲到完成結果
    S-->>A: 作為過期結果拒絕
    B-->>S: 世代 2 的完成結果
    S-->>B: 交付給相符的等待
```

**身分包含執行個體世代。** 重複使用的數值控制代碼或路徑名不足以識別來源。

**生命週期覆蓋。** 關閉、取代、取消與完成都查詢同一登錄。過期事件按協定丟棄或報告，而不是套用到錯誤的擁有者。

**執行階段整合。** 原生完成登錄接入現有 Romacs 等待模型；輪詢不能替代來源身分。

---

<small>更多見：[共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
