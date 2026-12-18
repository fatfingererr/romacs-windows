# Emacs Lisp 執行階段與 Lisp 機器模擬器

Emacs Lisp 執行階段是真正的 Emacs Lisp 機器模擬器的核心，而不是附加在傳統編輯器上的指令碼介面。本章各頁從語言職責逐步講到狀態所有權與執行。

<ArchifyDiagram name="architecture-runtime-index" />

**閱讀路徑。**

1. [職責劃分](/zh-tw/architecture/runtime/responsibility-split)
2. [Rust 虛擬機器](/zh-tw/architecture/runtime/rust-machine)
3. [Emacs Lisp](/zh-tw/architecture/runtime/emacs-lisp)
4. [編輯器狀態](/zh-tw/architecture/runtime/editor-state)
5. [執行回合與等待](/zh-tw/architecture/runtime/turns-and-waits)
6. [使用中映像](/zh-tw/architecture/runtime/live-images)
7. [背景工作虛擬機器](/zh-tw/architecture/runtime/worker-vms)
8. [相容性與驗證](/zh-tw/architecture/runtime/compatibility)

---

<small>更多見：[Romacs 架構](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
