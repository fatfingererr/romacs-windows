# 系統分層

每一層負責不同型別的決策。依賴應指向範圍狹窄的契約，而不是讓應用程式主機成為無所不包的整合點。

| 層級 | 負責 | 不負責 |
| --- | --- | --- |
| 應用程式主機 | 原生事件、啟動、批次執行、計時器、繪製排程 | Lisp 求值或編輯器策略 |
| Lisp 機器 | 物件、GC、讀取器、求值器、編譯器、原始函式、命令迴圈 | GPU 或視窗系統實作 |
| 編輯器狀態 | 文字、標記、屬性、覆蓋層、復原、交易、宣告 | 求值或呈現 |
| 顯示契約 | 不可變影格資料與由版面配置擁有的輸入 | 算繪策略 |
| 呈現 | 字型樣式、字型、版面配置、場景、GPU 繪製 | Lisp 可見的狀態變更 |
| Lisp | 命令、模式、鍵對應、UI 組合、使用者策略 | 原生物件記憶體實作 |
| 服務 | 外部執行階段與獨立生命週期 | 直接存取 VM 記憶體 |

```mermaid
flowchart BT
    Contracts[純資料與協定 crate] --> VM[VM]
    Contracts --> Store[編輯器狀態]
    Contracts --> Display[呈現]
    Lisp[Lisp 策略] --> VM
    VM --> Host[主機 trait]
    Display --> Host
```

**關鍵規則。** 純元件無需構造 VM 即可測試，VM 也無需構造算繪器即可測試。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
