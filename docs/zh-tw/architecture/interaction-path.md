# 主要互動路徑

一次輸入會跨越三個所有權領域：主機排程工作，VM 修改編輯器狀態，顯示層取用不可變結果。

<ArchifyDiagram name="interaction-path" />

**狀態變化止於快照。** 版面配置與算繪不能回呼以修改緩衝區。因此，緩慢的繪製只會延遲呈現，不會重寫編輯器歷史。

**等待必須顯式表達。** 未完成的 I/O 操作會在原生堆疊之外暫停執行回合。主機可以排程無關工作，無需在命令內部巢狀第二個事件迴圈。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
