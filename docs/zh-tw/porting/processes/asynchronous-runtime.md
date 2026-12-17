# 非同步處理程序執行階段

原生處理程序執行擴充現有 Romacs 執行階段，而不是新增 Windows 專用啟動器或事件迴圈。

**共用 Lisp 介面。** 處理程序建立、通道、篩選器、哨兵、結束狀態、取消與標準 I/O 行為保持現有語意。

**原生機制。** Windows 控制代碼與 I/O 完成埠提供非同步完成。登錄把它們轉換為 Romacs 來源與等待事件。

```mermaid
flowchart LR
    Request[Lisp 處理程序請求] --> Shared[共用處理程序模型]
    Shared --> Native[原生處理程序配接器]
    Native --> IOCP[完成項目登錄]
    IOCP --> Shared
    Shared --> Owner[所屬 VM 套用效果]
```

**排除項。** POSIX `fork` 或訊號模擬、忙碌輪詢、巢狀阻塞迴圈與第二套非同步執行階段都不在設計內。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
