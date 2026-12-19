# Romacs 入門教學

這套教學幫助 Emacs 初學者建立理解 Romacs 所需的心智模型，而不是一開始就讀實作細節。你只需要知道 buffer、命令與少量 Elisp，不需要並行或 Rust 背景。

每課都按同一方式展開：直覺比喻、具體例子、流程圖、常見誤解與簡短自測。

## 學習路線

| 課程 | 問題 | 學完後能解釋什麼 |
| --- | --- | --- |
| [第 1 課：不可變影格](/zh-tw/tutorial/immutable-frames) | 舊畫面正在繪製時，編輯器怎樣繼續變化？ | 穩定顯示版本、過期影格，以及為什麼丟影格不會丟編輯 |
| [第 2 課：執行環境](/zh-tw/tutorial/execution-environment) | 誰執行命令、背景計算或繪製畫面？ | 主機、主 VM、編輯器狀態、worker、算繪器與外部處理程序的角色 |
| [第 3 課：計算或等待](/zh-tw/tutorial/computation-or-waiting) | 慢工作該用 worker VM 還是 parked turn？ | CPU 與 I/O 瓶頸、凍結輸入和明確等待點 |
| [第 4 課：航班查詢](/zh-tw/tutorial/flight-query) | 一個完整的非同步命令長什麼樣？ | 發起請求、執行完成 callback、檢查新鮮度並更新 buffer |

## 怎樣學習

1. 每次讀一課，用自己的話畫出流程。
2. 先回答自測，再進入下一課。
3. 不要只背 API 名稱，重點是所有權、等待點與結果新鮮度。
4. 心智模型清楚後，再讀架構契約。

## 教學與架構指南

教學負責說明**怎樣理解系統**；架構章節記錄更精確的契約。可以搭配[不可變影格架構指南](/zh-tw/architecture/learning-from-emacs)與[執行環境架構指南](/zh-tw/architecture/execution-environment)。

從[第 1 課：不可變影格](/zh-tw/tutorial/immutable-frames)開始。
