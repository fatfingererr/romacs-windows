# 來源世代

帶世代標籤的來源身分，防止較早資源生命週期的遲到完成結果恢復較新的操作。

<ArchifyDiagram name="porting-runtime-source-generations" />

**身分包含執行個體世代。** 重複使用的數值控制代碼或路徑名不足以識別來源。

**生命週期覆蓋。** 關閉、取代、取消與完成都查詢同一登錄。過期事件按協定丟棄或報告，而不是套用到錯誤的擁有者。

**執行階段整合。** 原生完成登錄接入現有 Romacs 等待模型；輪詢不能替代來源身分。

---

<small>更多見：[共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
