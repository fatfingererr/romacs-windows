# 執行階段能力邊界

VM 求值、共用記憶體、背景工作 VM 啟動與使用中映像是獨立能力層。一層的證據不能證明其他層。

```mermaid
flowchart TD
    VM[原生 VM 求值] --> Lisp[Core Lisp 行為]
    VM --> Host[原生主機能力]
    Heap[共用檔案堆積語意] --> Isolate[背景工作 VM 啟動]
    Mapping[固定位址對應語意] --> Image[使用中映像]
    Lisp -. 不蘊含 .-> Isolate
    Lisp -. 不蘊含 .-> Image
```

**共用檔案堆積**需要對應、所有權、凍結輸入與復原行為。**使用中映像**還需要位址與原子復原契約。

**原始碼載入路徑。** 啟動時從原始碼載入 Lisp 本身就是完整執行路徑，但不是快照復原的證據。

**靜態基線。** 能力矩陣記錄固定版本的 Windows 原始碼樹中存在哪些能力層。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
