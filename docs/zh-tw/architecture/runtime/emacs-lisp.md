# Emacs Lisp

Emacs Lisp 是命令、模式、策略與擴充性的執行階段語言。GNU Lisp 提供相容性語料庫；Romacs Lisp 增加機器特有功能。

**Lisp 負責：**

- 命令定義及呼叫它們的鍵對應；
- 主模式與次要模式；
- 啟動組合與使用者選項；
- UI 行為與服務編排；
- 應在執行階段保持可修改的整合。

```mermaid
flowchart LR
    GNU[GNU Lisp 相容性來源] --> Loadup[Loadup]
    Romacs[Romacs 專用 Lisp] --> Loadup
    Init[使用者初始化] --> Loadup
    Loadup --> Commands[命令與模式]
    Commands --> Primitives[原生 VM 原始函式]
```

**相容性規則。** GNU 是預期行為的來源，而不是內部架構的範本。有意為之的行為差異會在 `ledger/divergences/` 中留下具名記錄，並在可觀察邊界新增相容性測試。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [Lisp 樹](https://github.com/romacs-org/romacs/tree/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/lisp) `d82d94c3`</small>
