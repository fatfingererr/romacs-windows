# WTF-8 路徑表示

WTF-8 讓 Windows 路徑文字跨越 Rust 與 Lisp 邊界，而不假定每條原生路徑都是有效 UTF-8。

```mermaid
flowchart LR
    Wide[Windows 寬字元路徑] --> WTF8[WTF-8 表示]
    WTF8 --> Lisp[Lisp 可見路徑]
    Lisp --> WTF8
    WTF8 --> Wide
    Wide --> Identity[相同原生檔案身分]
```

**邊界規則。** 轉換發生在顯式主機介面。任意文字不會僅因使用相同字串型別就被當作路徑。

**無損轉換規則。** 不能為了方便而用有損字元取代原生路徑資料。無效路徑輸入在邊界失敗，而不是定址另一個檔案。

**與標準化路徑的關係。** WTF-8 保留表示；標準化解碼與路徑正規化保留身分。兩者都是必需的，不能互相替代。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
