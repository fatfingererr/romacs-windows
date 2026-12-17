# 原生處理程序

Windows 處理程序透過完成項目登錄與現有處理程序、通道、篩選器與哨兵模型整合到 Romacs。

```mermaid
flowchart LR
    Lisp[Lisp 處理程序 API] --> Runtime[Romacs 處理程序執行階段]
    Runtime --> Registry[IOCP 支援的來源登錄]
    Registry --> Create[CreateProcessW 與控制代碼列表]
    Create --> Child[原生子處理程序與作業所有權]
    Child --> Registry
    Registry --> Events[篩選器、哨兵與等待事件]
    Events --> Lisp
```

**閱讀路徑。**

1. [非同步處理程序執行階段](/zh-tw/porting/processes/asynchronous-runtime)
2. [完成項目登錄](/zh-tw/porting/processes/completion-registry)
3. [處理程序建立](/zh-tw/porting/processes/process-creation)
4. [處理程序事件](/zh-tw/porting/processes/process-events)
5. [同步處理程序呼叫](/zh-tw/porting/processes/synchronous-process)
6. [命令執行](/zh-tw/porting/processes/command-execution)
7. [家目錄語意](/zh-tw/porting/processes/home-directory)
8. [失敗與復原](/zh-tw/porting/processes/failure-recovery)
9. [處理程序能力邊界](/zh-tw/porting/processes/capability-boundary)

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
