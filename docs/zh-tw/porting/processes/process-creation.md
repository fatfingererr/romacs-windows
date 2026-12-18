# 處理程序建立與所有權

`CreateProcessW` 透過顯式可繼承控制代碼列表及明確的工作物件或父處理程序所有權啟動原生子處理程序。

**建立契約。**

- 明確建構原生命令列與環境。
- 只把預期控制代碼標為可繼承。
- 向子處理程序傳遞顯式控制代碼列表。
- 建立 stdio 端點，並關閉未使用的父端或子端。
- 把子處理程序生命週期關聯到宣告的編輯器、工作物件或服務擁有者。

<ArchifyDiagram name="porting-processes-process-creation" />

**安全性與資源規則。** 寬泛繼承可能洩漏無關資源。控制代碼列表約束與清理是處理程序正確性的一部分，不是選用的強化措施。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
