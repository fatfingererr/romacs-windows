# 處理程序與服務邊界

核心 Lisp 機器模擬器保持可獨立運作。外部執行階段與獨立狀態透過顯式 C ABI 或處理程序邊界整合，而不是成為隱藏的建置依賴。

<ArchifyDiagram name="architecture-services-index" />

**閱讀路徑。**

1. [邊界選擇](/zh-tw/architecture/services/boundary-selection)
2. [服務契約](/zh-tw/architecture/services/service-contract)
3. [服務範例](/zh-tw/architecture/services/examples)
4. [傳輸與生命週期](/zh-tw/architecture/services/transport-lifecycle)

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
