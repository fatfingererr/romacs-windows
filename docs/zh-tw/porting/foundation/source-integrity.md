# 原始碼完整性

檢出與編譯器預設值不能悄悄改變原始碼檔案、相容性測試夾具或被測量的行為。

**原始碼慣例。**

- 原始碼工作區明確使用 LF 換行。
- 固定版本的測試輸入保留其原始位元組。
- 編譯器診斷與目標條件在所屬元件接受稽核。
- 產生檔案與原始碼檔案明確區分。

```mermaid
flowchart LR
    Checkout[受控檢出] --> Attributes[換行屬性]
    Attributes --> Compiler[經稽核的編譯器配置]
    Compiler --> Tests[未修改的相容性輸入]
    Tests --> Evidence[可復現證據]
```

**相容性規則。** 為了讓測試通過而正規化夾具，改變的是測試而不是實作。因此，完整性檢查必須先於行為比較。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [上游架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
