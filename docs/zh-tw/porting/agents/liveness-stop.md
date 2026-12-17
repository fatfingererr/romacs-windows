# 存活與停止通道

存活狀態由實際鎖定持有者的身分確定；終止使用獨立控制路徑，而不是可能已阻塞的工作階段。

```mermaid
flowchart TD
    Lock[鎖定記錄] --> Check{擁有者處理程序與身分有效？}
    Check -->|否| Stale[過期鎖定復原]
    Check -->|是| Live[使用中的持久主機]
    Live --> Stop[獨立停止連線]
    Stop --> Verify[確認處理程序與世代]
    Verify --> Terminate[終止並清理所有權]
```

**存活規則。** 鎖定檔存在本身不能證明處理程序存活。處理程序 ID 被重複使用時，必須檢查身分，而不是向剛好取得該重複使用 ID 的任意處理程序傳送訊號。

**停止規則。** 主工作階段壅塞時，停止路徑仍須可用。完成結果必須確認目標主機與世代已結束，不能過早報告成功。

---

<small>更多見：[服務契約](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/CONTRACT.md) `7335923d`</small>
