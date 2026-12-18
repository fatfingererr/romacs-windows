# 並行與回應性

Romacs 讓 Lisp 可見的語意維持循序執行，同時允許獨立工作在其他位置執行。選擇正確機制時應考量所有權，而非一律偏好使用執行緒。

<ArchifyDiagram name="architecture-concurrency-index" />

**閱讀路徑。**

1. [並行機制](/zh-tw/architecture/concurrency/mechanisms)
2. [暫停機制](/zh-tw/architecture/concurrency/parking)
3. [緩衝區寫入宣告](/zh-tw/architecture/concurrency/buffer-claims)
4. [背景工作隔離](/zh-tw/architecture/concurrency/worker-isolation)
5. [處理程序與算繪執行](/zh-tw/architecture/concurrency/process-render)
6. [並行設計檢查](/zh-tw/architecture/concurrency/design-checks)

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
