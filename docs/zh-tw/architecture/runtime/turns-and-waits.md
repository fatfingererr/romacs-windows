# 執行回合與等待

由主機暫停的執行回合既保留順序 Lisp 語意，又不會讓 I/O 等待佔用原生堆疊或阻塞無關的編輯器活動。

```mermaid
stateDiagram-v2
    [*] --> Ready
    Ready --> Running: 主機排程執行回合
    Running --> Parked: 操作等待 I/O
    Parked --> Ready: 完成、取消或逾時
    Running --> Publishing: 執行回合完成
    Publishing --> Ready: 不可變影格已發行
```

**執行中的執行回合**執行命令、到期的計時器與視窗變化掛鉤。可見變更在明確定義的邊界發生於狀態擁有者。

**暫停的執行回合**保留可復原的計算，無需遞迴進入主機事件迴圈。完成結果帶有足夠身分資訊，可在所有權變化後拒絕過期結果。

**必需行為。** 取消與退出必須能到達等待點，佇列必須有上限，並且只有結果仍對應相關編輯器狀態時，擁有者才套用。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [主機暫停](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-vm/src/park.rs) `d82d94c3`</small>
