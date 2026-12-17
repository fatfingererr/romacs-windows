# 外部表面

外部表面允許另一個處理程序產生影格，同時不讓它存取 VM 記憶體或 Romacs 表面的內部所有權。

```mermaid
flowchart LR
    Producer[外部影格生產者] --> Wire[具版本的傳輸記錄]
    Wire --> Import[資源匯入與驗證]
    Import --> Runtime[顯示執行階段]
    Runtime --> GPU[算繪器裝置]
    Producer -. 生命週期與世代 .-> Import
```

**傳輸契約定義：**共用資源生命週期、生產者與消費者同步、裝置相容性、有上限的佇列、失敗復原與流所有權。

**不直接繪製。** 生產者提供資料或可匯入資源，由顯示執行階段負責組合進 Romacs。

**失敗隔離。** 停滯的生產者不能阻塞主 VM。無效資源或已結束的世代會被拒絕並報告，不會留下被部分採用的影格。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
