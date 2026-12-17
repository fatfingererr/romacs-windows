# Rust 機器

`romacs_vm::Vm` 型別表示一台 Lisp 機器。Rust 實作那些正確性依賴原生所有權、記憶體配置或可預測底層行為的設施。

```mermaid
flowchart TD
    Vm[romacs_vm::Vm] --> Objects[物件記憶體與 GC]
    Vm --> Read[讀取器]
    Vm --> Eval[求值器與編譯器]
    Vm --> Prim[原始函式]
    Vm --> Buffers[緩衝區與文字]
    Vm --> Proc[處理程序與計時器]
    Vm --> Syntax[語法基礎設施]
```

**原生設施包括：**讀取與求值、載入、物件根參照、正規表示式、JSON、tree-sitter、語法摘要、處理程序監督以及顯示主機整合。

**邊界規則。** 原生加速並不要求每項底層操作都經由 Lisp。反過來，原生程式碼也不會把使用者策略隱藏為固定的應用行為；命令與模式仍是 Lisp 程式。

**原始碼定位。** 執行階段地圖將 `crates/romacs-vm` 標為擁有者，並把 `romacs-store`、`romacs-core` 等純元件與求值分開。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [romacs-vm](https://github.com/romacs-org/romacs/tree/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm) `d82d94c3`</small>
