# 背景工作虛擬機器

背景工作虛擬機器基於凍結輸入執行純函式、CPU 密集的 Elisp。它們透過訊息與所屬虛擬機器交換資料，而不共用可變 Lisp 物件。

<ArchifyDiagram name="architecture-runtime-worker-vms" />

**適合的工作**包括解析、搜尋、同步，以及輸入可凍結、輸出為資料的轉換。

**不適合的工作**包括任意修改使用中的緩衝區或直接存取主機資源。這些操作應由所屬虛擬機器或外部服務執行。

**時效性規則。** 結果與輸入版本關聯。較新的編輯會使舊結果過期，而不允許背景計算覆蓋這些編輯。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
