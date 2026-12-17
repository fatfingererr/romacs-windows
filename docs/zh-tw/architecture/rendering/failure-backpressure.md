# 顯示失敗與背壓

呈現失敗不能演變為編輯器狀態失敗。背壓應優先保證影格的時效性，而不是積累無限的過時繪製歷史。

| 情況 | 必需回應 |
| --- | --- |
| 繪製前到達新快照 | 合併或丟棄已被取代的呈現工作 |
| 外部生產者停滯 | 保持 VM 回應，並限制等待時間 |
| GPU 或表面錯誤 | 在主機／顯示邊界報告，並嘗試明確的復原 |
| 資源世代結束 | 拒絕舊控制代碼並重新協調 |
| 佇列接近上限 | 應用顯式背壓，而不是無限分配 |

```mermaid
flowchart TD
    New[新快照] --> Check{有舊繪製排隊？}
    Check -->|是| Drop[丟棄被取代的工作]
    Check -->|否| Paint[準備繪製]
    Drop --> Paint
    Paint --> Result{表面有效？}
    Result -->|是| Present[呈現]
    Result -->|否| Recover[主機復原與錯誤事件]
```

編輯器始終是狀態來源；復原過程根據有效快照重建呈現，而不是要求算繪器修復編輯器資料。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
