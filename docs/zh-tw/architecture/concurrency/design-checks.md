# 並行設計檢查

只有明確寫下所有權、身分與失敗行為，並行設計才可審查。

1. 指出每個可變輸入與輸出的擁有者。
2. 定義跨越每個邊界的快照、訊息或協定。
3. 規定取消、逾時、退出與過期結果行為。
4. 設定佇列上限與背壓策略。
5. 定義執行緒或處理程序失敗的傳播方式。
6. 把共用契約與實作它的原生機制分開。
7. 同時測試成功完成，以及遲到或無效工作的拒絕。

```mermaid
flowchart LR
    Owner[擁有者] --> Protocol[有上限的協定]
    Protocol --> Identity[請求與來源身分]
    Identity --> Limits[逾時與佇列上限]
    Limits --> Failure[失敗與取消]
    Failure --> Apply[循序擁有者決策]
```

缺少任何一項答案都是設計缺口，而不是可以留到負載下再發現的實作細節。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
