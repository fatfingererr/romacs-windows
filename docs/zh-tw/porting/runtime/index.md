# 原生執行階段

原生執行階段設計把 Windows 身分、安全性、檔案與完成來源連結到共用 VM。閱讀路徑從能力開始，以 Lisp 層證據結束。

```mermaid
flowchart TD
    Security[來源、端點、SID 與 ACL] --> Paths[WTF-8 與標準化路徑]
    Paths --> Identity[檔案與使用者身分]
    Identity --> Save[取代、鎖與備份]
    Security --> Sources[帶世代標籤的來源]
    Sources --> VM[原生 VM 求值]
    VM --> Stack[有上限的堆疊成長]
    Stack --> Lisp[Core Lisp 相容性]
```

**閱讀路徑。**

1. [原始碼與端點安全性](/zh-tw/porting/runtime/source-endpoint-security)
2. [原生語意](/zh-tw/porting/runtime/native-semantics)
3. [WTF-8 路徑](/zh-tw/porting/runtime/wtf8-paths)
4. [檔案與使用者身分](/zh-tw/porting/runtime/file-user-identity)
5. [原子儲存與取代](/zh-tw/porting/runtime/atomic-save)
6. [編輯器鎖定](/zh-tw/porting/runtime/editor-locks)
7. [時區語意](/zh-tw/porting/runtime/timezones)
8. [原生程式庫載入](/zh-tw/porting/runtime/native-library-loading)
9. [原始碼世代](/zh-tw/porting/runtime/source-generations)
10. [原生 VM 求值](/zh-tw/porting/runtime/native-vm)
11. [執行階段一致性](/zh-tw/porting/runtime/runtime-parity)
12. [有上限的堆疊成長](/zh-tw/porting/runtime/stack-growth)
13. [Core Lisp 相容性](/zh-tw/porting/runtime/lisp-compatibility)
14. [執行階段能力邊界](/zh-tw/porting/runtime/capability-boundaries)

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
