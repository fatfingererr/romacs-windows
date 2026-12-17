# 主要互動路徑

一次輸入會跨越三個所有權領域：主機排程工作，VM 修改編輯器狀態，顯示層取用不可變結果。

```mermaid
sequenceDiagram
    participant H as 應用程式主機
    participant V as 主 VM
    participant S as 編輯器儲存
    participant L as 版面配置
    participant R as 算繪執行緒
    H->>V: 開始一個由主機暫停的執行回合
    V->>V: 執行命令、計時器與掛鉤
    V->>S: 在緩衝區寫入宣告下編輯
    V-->>H: 在非同步等待處暫停，或完成執行
    V->>L: 發行不可變影格輸入
    L->>R: 場景與繪製資料
    R->>H: 呈現 GPU 表面
```

**狀態變化止於快照。** 版面配置與算繪不能回呼以修改緩衝區。因此，緩慢的繪製只會延遲呈現，不會重寫編輯器歷史。

**等待必須顯式表達。** 未完成的 I/O 操作會在原生堆疊之外暫停執行回合。主機可以排程無關工作，無需在命令內部巢狀第二個事件迴圈。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
