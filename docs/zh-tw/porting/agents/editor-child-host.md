# 編輯器子處理程序 AI 代理主機

編輯器子處理程序形式把 `romacs-agent-host` 作為編輯器的子處理程序執行，並透過標準輸入與輸出交換有大小上限的記錄。

```mermaid
flowchart LR
    Lisp[AI 代理 Lisp UI] --> Editor[編輯器處理程序]
    Editor -->|stdin 與 stdout| Host[romacs-agent-host]
    Host --> Harness[AI 代理執行框架]
    Host --> Journal[聊天與記錄檔項目]
    Editor --> Ownership[編輯器子處理程序生命週期]
    Ownership --> Host
```

**保留的行為。** 聊天、核准、中斷、停止、恢復、分叉、記錄檔、重播與 AI 代理看板使用既定主機協定。

**所有權。** 工作階段生命週期跟隨編輯器。關閉編輯器並不會自動把這種形式轉變成持久服務。

**協定。** 結構化記錄與錯誤會透過 stdio 傳遞；shell 包裝程式不重新定義 AI 代理策略。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
