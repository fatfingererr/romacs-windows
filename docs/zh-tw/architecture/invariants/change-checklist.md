# 架構變更檢查清單

改變架構的補丁，應讓審查者能從變更本身看出邊界、證據與文件影響。

1. 找出受影響的所有權與依賴邊界。
2. 指出允許該變更的契約或不變條件。
3. 新增跨越邊界測試行為的測試。
4. 說明原生機制，但不把它當作共用契約。
5. 記錄 GNU 可見的有意差異。
6. 更新受影響的元件、儲存庫地圖與服務契約文件。

```mermaid
flowchart LR
    Change[提議的變更] --> Boundary[邊界說明]
    Boundary --> Tests[行為與失敗測試]
    Tests --> Divergence[相容性處置]
    Divergence --> Docs[契約文件]
    Docs --> Review[可審查的架構變更]
```

**完成標準。** 實作、測試與文件必須講述同一個所有權故事。依靠繞過這些邊界才能工作的功能並不完整。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
