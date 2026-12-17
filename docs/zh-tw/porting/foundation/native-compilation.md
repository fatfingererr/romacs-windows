# 原生編譯邊界

原生編譯調整原始碼結構與所有權型別，但不取代它們所實作的子系統。

**Tree-sitter 介面。** MSVC 不支援受影響介面使用的 C `[static N]` 引數語法。移除不受支援的標註，可以保留解析器 API 與連結文法的設計。

**描述元所有權。** `OwnedFd` 仍為 Unix 專用。Windows 控制代碼不能被宣告為可與 Unix 描述元互換；所有權與傳遞使用適當的原生型別。

**等待抽象。** 臨時等待型別不定義第二執行階段。處理程序架構收斂到共用來源、通道、篩選器與哨兵契約。

```mermaid
flowchart TD
    Source[共用子系統原始碼] --> Syntax[可移植編譯器語法]
    Source --> Ownership[原生所有權型別]
    Syntax --> Link[原生連結]
    Ownership --> Link
    Link --> Same[相同 Romacs 行為契約]
```

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
