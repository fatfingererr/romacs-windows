# 用暫停取代巢狀阻塞

暫停會把暫停的計算移出原生堆疊。主機無需進入遞迴事件迴圈，就能排程另一個執行回合。

```mermaid
sequenceDiagram
    participant H as 主機排程器
    participant V as 主 VM
    participant I as I/O 來源
    H->>V: 執行執行回合 A
    V->>I: 啟動非同步操作
    V-->>H: 暫停執行回合 A
    H->>V: 執行無關的執行回合 B
    I-->>H: A 的完成通知
    H->>V: 身分有效時恢復 A
```

**完整的暫停契約包括：**來源身分、完成身分、取消、逾時、退出行為，以及可見效果的明確擁有者。

**過期完成結果不得套用。** 重新啟動、來源取代或所有權變化，會使與較早等待關聯的身分失效。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
