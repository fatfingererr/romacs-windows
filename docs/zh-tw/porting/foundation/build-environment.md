# 原生建置環境

建置使用現有 Rust 工作區與 MSVC 原生依賴圖，同時把建置工具和執行階段依賴分開。

| 依賴類別 | 作用 | 執行階段結果 |
| --- | --- | --- |
| MSVC 與 Windows SDK | 編譯原生 C、C++ 與 Rust 目標 | 原生 Windows 二進位檔 |
| Rust 工具鏈 | 建置固定版本的工作區 | 無語言執行階段墊片 |
| 原生程式庫 | 提供配置器、字型、FFI 與解析設施 | 顯式原生依賴 |
| 建置工具 | 執行 configure 或輔助建置步驟 | 絕不構成 POSIX 執行階段要求 |

**來源規則。** 依賴來源、目標三元組、編譯器與配置必須可稽核。用於執行原生程式庫建置指令碼的 shell，不會因此成為編輯器必需的 shell。

**架構規則。** 建置便利性不能成為取代 Romacs 子系統或引入第二執行階段的理由。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
