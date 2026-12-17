# 儲存庫地圖

儲存庫地圖將架構職責對應到原始碼位置。每頁聚焦原始碼樹的一部分，讓變更能從真正的擁有者開始。

```mermaid
flowchart TD
    Core[核心應用程式與編輯器] --> Display[顯示與內容]
    Core --> Execution[執行與整合]
    Display --> Tests[測試與治理]
    Execution --> Tests
    Tests --> Top[最上層契約]
    Top --> Docs[文件分支]
```

**閱讀路徑。**

- [核心應用程式與編輯器](/zh-tw/architecture/repository-map/core)
- [顯示與內容](/zh-tw/architecture/repository-map/display)
- [執行與整合](/zh-tw/architecture/repository-map/execution)
- [測試與治理](/zh-tw/architecture/repository-map/tests-governance)
- [最上層結構](/zh-tw/architecture/repository-map/top-level)
- [文件分支](/zh-tw/architecture/repository-map/docs-branch)

本章所有原始碼連結都固定到不可變 commit，而不是分支名稱。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
