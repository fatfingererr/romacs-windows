# 原生 VM 求值

Windows 應用連結真正的 Romacs 讀取器、求值器、回收器、原始函式與 Lisp 載入路徑。批次與圖形入口共用同一個 VM 實作。

```mermaid
flowchart LR
    Host[Windows 應用程式主機] --> Load[共用 Lisp 載入路徑]
    Load --> Reader[共用讀取器]
    Reader --> Eval[共用求值器與編譯器]
    Eval --> GC[共用物件記憶體與回收器]
    Eval --> Prims[原生原始函式]
    Prims --> Windows[Windows 能力邊界]
```

**不是示範語言。** 小型求值器或主機側指令碼不能替代 Emacs Lisp 相容性。

**原生整合邊界。** 平台特有程式碼提供路徑、檔案、處理程序、顯示與安全性機制；求值器與 Lisp 可見語意保持共用。

**證據逐層建立。** 連結、首次求值、loadup、原始函式行為與整合編輯是獨立證據層；某一層成功不自動證明下一層。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
