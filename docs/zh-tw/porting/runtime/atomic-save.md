# 原子儲存與取代

儲存是複合正確性操作，涉及內容、取代、ACL、資料流、備份、鎖與復原。

<ArchifyDiagram name="atomic-save" />

**後設資料規則。** ACL 與替代資料流是檔案操作的一部分。僅成功寫入主要資料流不能證明儲存正確。

**鎖規則。** 必須遵守共用與編輯器鎖定，而不是繞過。失敗時應留下明確的復原路徑與可處理錯誤。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
