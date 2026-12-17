# 標準化路徑

路徑轉換具有冪等性：反覆跨越原生或協定邊界，不會改變路徑所識別的檔案。

```mermaid
flowchart LR
    Input[編碼或原生輸入] --> Boundary[單一標準化路徑邊界]
    Boundary --> Decode[按上下文進行百分號解碼]
    Decode --> Native[原生路徑表示]
    Native --> Lossless[無損編解碼且不漂移]
    Lossless --> Boundary
```

**設計規則。**

- 區分路徑語法與任意文字。
- 只在擁有該編碼的路徑上下文中解碼。
- 保留原生分隔符號、大小寫行為與名稱空間規則。
- 讓重複轉換具有冪等性。
- 避免在臨時 Lisp 字串操作中轉換路徑。

**失敗規則。** 無效或無法表示的輸入必須產生錯誤，而不是透過有損取代指向另一個檔案。

**驗證形式。** 無損轉換、重複轉換、編碼分隔符號與標準化身分的測試案例都測試同一個邊界。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
