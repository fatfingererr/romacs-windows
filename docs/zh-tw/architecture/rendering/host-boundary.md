# 顯示主機邊界

應用程式主機把原生事件與表面轉換為共用契約。平台細節終止於這條邊界，而不是形成第二套編輯器模型。

```mermaid
flowchart LR
    Events[原生視窗與輸入事件] --> Translate[主機轉換]
    Translate --> Commands[共用 VM 命令路徑]
    Surface[原生視窗表面] --> Runtime[顯示執行階段]
    Runtime --> Snapshot[共用影格契約]
    Snapshot --> Surface
```

**輸入側。** 鍵盤、文字組合、剪貼簿與指標事件轉換為普通 VM 命令或編輯器操作。

**輸出側。** 主機擁有原生表面，並把它連線到顯示執行階段。字型、GPU 選擇與視窗行為留在求值器之外。

**可移植性規則。** 原生機制可以改變事件表示或表面所有權，但不能改變緩衝區寫入宣告、Lisp 可見命令或快照不可變性。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
