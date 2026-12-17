# 緩衝區寫入宣告

每個緩衝區的寫入宣告將單個緩衝區的變更序列化，同時不會把整個編輯器變成一個全域鎖定資源。

```mermaid
flowchart LR
    A[命令 A] --> CA[宣告緩衝區 A 寫入權]
    B[命令 B] --> CB[宣告緩衝區 B 寫入權]
    CA --> TA[交易 A]
    CB --> TB[交易 B]
    TA --> SA[快照版本 A]
    TB --> SB[快照版本 B]
```

**宣告範圍狹窄。** 命令只持有修改所需的宣告，並在明確邊界釋放。不能跨越無上限等待持有宣告。

**多資源交易需要順序。** 取得順序、完成順序與快照可見性共同防止鎖順序迴圈和部分應用狀態。

**獨立緩衝區保持獨立。** 編輯緩衝區 A 時，不應僅因此就要求排除緩衝區 B 的工作。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3` · [緩衝區寫入宣告](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/crates/romacs-core/src/claims.rs) `d82d94c3`</small>
