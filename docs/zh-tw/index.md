---
layout: home

hero:
  name: Romacs for Windows
  text: 以圖解理解原生 Lisp 機器模擬器
  tagline: 循序漸進地理解 Rust 與 Emacs Lisp 執行階段、不可變 GPU 顯示、處理程序所有權及原生 Windows 能力。
  actions:
    - theme: brand
      text: 從系統開始
      link: /zh-tw/architecture/
    - theme: alt
      text: 探索 Windows 設計
      link: /zh-tw/porting/
    - theme: alt
      text: 閱讀原始碼基線
      link: /zh-tw/reference/source-baseline

features:
  - title: 每頁聚焦一個概念
    details: 透過簡短而專注的頁面，從系統分層逐步學習所有權、協定、原生機制與驗證。
  - title: 先看圖，再讀細節
    details: 使用流程圖、時序圖、狀態圖與決策表說明每項契約的運作方式。
  - title: Rust 與 Emacs Lisp
    details: 理解 Rust 為何負責原生虛擬機器，而 Emacs Lisp 負責命令、模式、策略與擴充性。
  - title: 不可變來源參照
    details: 原始碼引用採用完整 commit hash 與 GitHub 永久連結，將設計契約和持續變化的分支狀態分開。
---

**兩份相輔相成的指南。**

[架構](/zh-tw/architecture/)說明 Romacs Lisp 機器模擬器的共同設計：求值、編輯器狀態、快照、並行、算繪、服務與不變條件。

[移植設計](/zh-tw/porting/)說明這些契約底層的原生 Windows 機制：路徑、SID、ACL、檔案、記憶體、視窗、處理程序與 AI 代理。

**選擇閱讀路徑。** 新讀者可從[系統分層](/zh-tw/architecture/system-layers)開始；關注 Windows 的讀者可從[移植原則](/zh-tw/porting/principles)開始；維護者可直接查閱[不可變能力矩陣](/zh-tw/porting/capability-matrix)。
