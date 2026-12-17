# 原子儲存與取代

儲存是複合正確性操作，涉及內容、取代、ACL、資料流、備份、鎖與復原。

```mermaid
sequenceDiagram
    participant E as 編輯器
    participant T as 臨時輸出
    participant F as 目標檔案
    participant B as 備份
    E->>T: 寫入完整內容並驗證
    E->>F: 檢查身分、共用與編輯器鎖定
    E->>B: 保留所需備份
    E->>F: 使用 ReplaceFileW 並保留後設資料
    alt 取代成功
        F-->>E: 已提交取代
    else 取代失敗
        E->>B: 還原或保留復原資料
        E-->>E: 如實回報失敗
    end
```

**後設資料規則。** ACL 與替代資料流是檔案操作的一部分。僅成功寫入主要資料流不能證明儲存正確。

**鎖規則。** 必須遵守共用與編輯器鎖定，而不是繞過。失敗時應留下明確的復原路徑與可處理錯誤。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
