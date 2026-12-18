# 保守的編輯器鎖定

編輯器鎖定協調競爭寫入者，其語意獨立於作業系統共用模式。

<ArchifyDiagram name="porting-runtime-editor-locks" />

**建立與取得不同。** 編輯器驗證所有權與身分，而不是把鎖定檔存在與否當作簡單布林值。

**競爭規則。** 不能僅為完成儲存而繞過有效的競爭鎖。使用者應收到衝突資訊與可用解決方式。

**過期鎖定規則。** 復原需要證明記錄的擁有者不再擁有有效宣告。清理必須可稽核，並避免刪除其他寫入者的狀態。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
