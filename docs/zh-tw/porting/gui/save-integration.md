# GUI 儲存整合

圖形儲存命令把原生路徑、身分、ACL、鎖、備份與取代能力組合成一次編輯器操作。

<ArchifyDiagram name="porting-gui-save-integration" />

**成功表示整個契約成功。** 只寫入主要資料流而缺少必需後設資料或復原行為，並不等價。

**使用者可見失敗。** 權限、共用、鎖定與取代失敗應保持足夠可區分性，以指導復原。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
