# 啟動與使用中映像

使用中映像讓初始化後的 Lisp 與工作階段狀態能夠跨越受監督的重新啟動。其契約不只是序列化物件，還涵蓋固定對應、外部資源、原子取代與復原。

<ArchifyDiagram name="architecture-runtime-live-images" />

**快照內容必須有明確所有權。** 原生控制代碼與外部執行階段不會僅因其識別碼被序列化就重新變得有效。

**原子性規則。** 只有完整且有效的新映像存在後，才能取代舊映像。失敗時，必須保留可用的舊映像，或提供明確的原始碼載入路徑。

**復原規則。** 復原映像絕不能假裝不可用的對應或資源語意已經成功。映像格式與主機能力契約必須一致。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
