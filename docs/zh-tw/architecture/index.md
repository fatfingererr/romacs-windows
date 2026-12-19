# Romacs 架構

Romacs 是以 Rust 編寫，並以 Emacs Lisp 作為程式設計介面的圖形化 Lisp 機器模擬器。本指南從整體系統出發，逐步說明讓各子系統保持獨立的契約。

<ArchifyDiagram name="architecture-index" />

**學習順序。**

1. [系統分層](/zh-tw/architecture/system-layers)介紹各元件及其職責。
2. [主要互動路徑](/zh-tw/architecture/interaction-path)跟隨一次輸入完成編輯與繪製。
3. [Romacs 的不可變影格](/zh-tw/architecture/learning-from-emacs)介紹穩定的顯示邊界。
4. [Romacs 的執行環境](/zh-tw/architecture/execution-environment)梳理所有者、執行者與等待。
5. [設計原則](/zh-tw/architecture/design-principles)解釋元件劃分背後的規則。
6. [閱讀指南](/zh-tw/architecture/reading-guide)梳理各個深入章節。

**深入章節。**

- [Emacs Lisp 執行階段與 Lisp 機器模擬器](/zh-tw/architecture/runtime/)——求值、語言、狀態、等待、映像與隔離執行個體。
- [顯示與算繪](/zh-tw/architecture/rendering/)——快照、版面配置、主機、外部表面與背壓。
- [並行與回應性](/zh-tw/architecture/concurrency/)——循序與並行執行中的所有權。
- [處理程序與服務邊界](/zh-tw/architecture/services/)——Rust、Lisp、C ABI 與外部處理程序之間的選擇。
- [架構不變條件](/zh-tw/architecture/invariants/)——可執行的相依性與行為規則。
- [儲存庫地圖](/zh-tw/architecture/repository-map/)——每項主要契約對應的原始碼位置。

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
