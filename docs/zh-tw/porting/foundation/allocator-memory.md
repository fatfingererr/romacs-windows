# 配置器與記憶體策略

配置器選擇與共用記憶體能力是顯式架構屬性，而不是不可見的建置取代。

**配置器契約。** Windows 建置透過修補後的 crate 與所需 retain 行為保留 jemalloc，不會悄悄取代為系統配置器。

**共用檔案堆積。** 基於共用檔案堆積的背景工作 VM 啟動需要對應、位址、所有權與復原語意。這些語意構成獨立能力契約；配置器的存在不能證明它們。

```mermaid
flowchart TD
    Allocator[jemalloc 策略] --> Objects[VM 物件分配]
    FileHeap[共用檔案堆積契約] --> Workers[背景工作 VM 啟動]
    FileHeap --> Images[映像對應要求]
    Objects -. 獨立關注點 .-> FileHeap
```

**設計限制。** 固定位址與共用對應行為必須按其本義實作和測試。條件編譯或不同配置器都不能替代這些能力。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d` · [共用架構](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/ARCHITECTURE.md) `7335923d`</small>
