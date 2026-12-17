# 相容性不變條件

相容性語料庫與有意差異必須保持可稽核，不能為了遷就實作而重塑。

**固定版本測試。** 除已宣告的排除項外，GNU 測試樹在其固定版本保持逐位元組一致。驗證依據可觀察的 Lisp 與命令行為。

**已宣告差異。** 有意差異在 `ledger/divergences/` 下形成單獨檔案，解釋行為與理由。

**如實回報失敗。** 無法滿足契約的操作必須報告錯誤，不能在執行了較弱或不同語意後仍回報成功。

```mermaid
flowchart LR
    Expected[GNU 預期行為] --> Test[相容性測試]
    Implementation[Romacs 實作] --> Test
    Test --> Match{可觀察行為一致？}
    Match -->|是| Pass[已驗證行為]
    Match -->|否| Decision{有意差異？}
    Decision -->|是| Record[差異記錄與測試]
    Decision -->|否| Fix[修正實作]
```

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
