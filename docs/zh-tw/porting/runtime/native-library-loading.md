# 原生程式庫載入

原生程式庫解析受到約束，避免外部呼叫依賴不受控的 DLL 搜尋位置。

**解析規則。**

- 確定目標程式庫及其原生依賴契約。
- 避免透過 `PATH` 或處理程序工作目錄隱式解析。
- 透過受限 Windows 程式庫機制載入。
- 缺少或不相容的程式庫必須報告為明確錯誤。

```mermaid
flowchart LR
    Name[請求的程式庫] --> Resolve[受限解析]
    Resolve --> Validate[架構與依賴驗證]
    Validate --> Load[原生 DLL 控制代碼]
    Load --> FFI[libffi 呼叫邊界]
    FFI --> VM[同步 VM 執行]
```

**FFI 邊界。** 外部呼叫在發起呼叫的 VM 上執行。崩潰可能終止處理程序，慢呼叫可能拖住 VM；有狀態或長時間工作應放在外部服務。

**證據區別。** 受限載入與 `libffi` 的存在，本身不能證明完整 Lisp 外部呼叫測試套件已通過。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
