# 原生 Windows 設計

Windows 設計在共用 Romacs 契約之下調整原生機制。本指南以能力為導向：路徑表示、身分、檔案、記憶體、處理程序、顯示與 AI 代理各有專門的設計邊界。

```mermaid
flowchart TD
    Principles[移植原則] --> Foundation[路徑、建置與記憶體]
    Foundation --> Runtime[身分、檔案與 VM 執行階段]
    Runtime --> GUI[視窗、輸入與顯示主機]
    Runtime --> Processes[原生處理程序執行階段]
    Processes --> Agents[AI 代理與本機服務契約]
    GUI --> Matrix[不可變能力矩陣]
    Agents --> Matrix
```

**學習路徑。**

1. [移植原則](/zh-tw/porting/principles)定義必須保持不變的內容。
2. [決策規則](/zh-tw/porting/decision-rules)解釋如何選擇原生機制。
3. [基礎機制](/zh-tw/porting/foundation/)涵蓋路徑、建置輸入、編譯、記憶體配置與協定。
4. [原生執行階段](/zh-tw/porting/runtime/)涵蓋身分、檔案、原始碼登錄、堆疊行為與 Lisp 相容性。
5. [圖形主機](/zh-tw/porting/gui/)涵蓋視窗、字型、輸入、儲存與顯示整合。
6. [處理程序](/zh-tw/porting/processes/)涵蓋完成、建立、事件、同步呼叫與復原。
7. [AI 代理](/zh-tw/porting/agents/)涵蓋 stdio 主機、本機服務、持久化、重播與生命週期。
8. [能力矩陣](/zh-tw/porting/capability-matrix)把實作陳述繫結到不可變 commit。

**靜態閱讀規則。** 每項實作陳述都指向完整 commit hash。設計契約與其實作證據屬於不同型別的陳述。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
