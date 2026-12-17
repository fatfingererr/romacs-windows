# 架構不變條件

不變條件讓架構意圖變得可執行。它們約束相依性、狀態所有權、相容性、原生程式碼與服務行為。

```mermaid
flowchart TD
    Dependencies[相依性規則] --> Ownership[所有權規則]
    Compatibility[相容性規則] --> Ownership
    Ownership --> Native[原生程式碼規則]
    Ownership --> Services[服務規則]
    Native --> Checklist[變更檢查清單]
    Services --> Checklist
```

**閱讀路徑。**

1. [相依性不變條件](/zh-tw/architecture/invariants/dependencies)
2. [所有權不變條件](/zh-tw/architecture/invariants/ownership)
3. [相容性不變條件](/zh-tw/architecture/invariants/compatibility)
4. [原生程式碼不變條件](/zh-tw/architecture/invariants/native-code)
5. [服務不變條件](/zh-tw/architecture/invariants/services)
6. [變更檢查清單](/zh-tw/architecture/invariants/change-checklist)

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
