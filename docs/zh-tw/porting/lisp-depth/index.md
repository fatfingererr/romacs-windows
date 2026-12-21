# Lisp 巢狀深度

Lisp 形式可以巢狀多深、展開多寬，是一個具有語意答案的資源問題。本組文件記錄針對原生 Windows 的完整研究：Romacs 在哪些路徑消耗原生堆疊、GNU Emacs 與 Neomacs 如何處理同一問題、在三者上實測得到的結果，以及讓任何執行緒、建置和作業系統都得到相同答案的設計。

**一句話說明問題。** 在這項工作之前，Romacs 是否接受深度巢狀的形式，取決於執行執行緒碰巧還剩多少原生堆疊：同一個 `(1+ (1+ … 0))`，在 Windows 主執行緒僅有 1 MiB 堆疊的最佳化命令列程式中，巢狀到 1,216 層就會被拒絕；在最佳化編輯器的 64 MiB 求值器執行緒中，卻能接受到 22,912 層；而過寬的 `and` 甚至可能終止整個處理程序。

**一句話說明答案。** 現在，資料物件轉換為編譯器形式以及每個編譯步驟，都統一計入常數 `NESTING_LIMIT`（16,384）；原生堆疊不足時，就在堆積區段上擴展；寬度由迴圈編譯；形式也由迴圈釋放。因此，同一個形式在任何環境中都會得到相同的值，或相同且可捕捉的 `(error "source nesting limit exceeded")`。

## 狀態

| | |
| --- | --- |
| 基線 | 上游 Romacs v0.3.0 [`a1abcc8d`][v030]，加上 Windows 移植與已簽章的終端機工作；下游 commit `1321fd4ccac237d5cecead484452e4f496f4b6cd` |
| 候選版本 | 兩個未簽章的下游 commit，最後一個為 `0d89782531023ec494d94e117a880b7c0dc01789`；樹為 `5f4b99150a00bab57efdb1f9d0b478de1052a9b0` |
| 狀態 | 2026 年 12 月 21 日，等待擁有者審核。**尚未發布**：候選 commit 不在任何公開遠端，因此本組文件僅以 hash 引用。上游、GNU Emacs 與 Neomacs 的引用均為永久連結 |
| 範圍 | 僅 `crates/romacs-vm`：13 個正式程式碼檔案（+288/−162 行）、4 個測試檔案、1 條差異記錄。沒有新增套件、`unsafe`、執行緒、直譯器或垃圾回收器 |

## 閱讀路徑

1. [Romacs 的原生堆疊消耗路徑](/zh-tw/porting/lisp-depth/runtime-paths)：Lisp 程式可能消耗原生堆疊的十四條路徑，以及其中哪些曾受執行緒影響。
2. [GNU Emacs](/zh-tw/porting/lisp-depth/gnu-emacs)：C 參考實作——一個計數器、讀取器與印出器的堆積式堆疊，以及 C 堆疊溢位後的復原。
3. [Neomacs](/zh-tw/porting/lisp-depth/neomacs)：Rust 參考實作——保留遞迴，透過取樣探測在堆積上擴展堆疊，並有一條迭代式位元組碼路徑。
4. [三種引擎比較](/zh-tw/porting/lisp-depth/comparison)：逐項比較機制，以及每種引擎是否解決了 Romacs 遇到的問題。
5. [深度量測](/zh-tw/porting/lisp-depth/measurements)：探測工具與所有資料表——開發和最佳化建置、四種堆疊大小、GNU 31.1 與 Neomacs 0.0.22。
6. [巢狀資源契約](/zh-tw/porting/lisp-depth/resource-contract)：每項操作受哪個限制約束，以及為什麼選擇 16,384。
7. [計數與成長設計](/zh-tw/porting/lisp-depth/design)：實作機制、對應程式碼，以及被替換的舊機制。
8. [Windows 最佳化建置的指令分派](/zh-tw/porting/lisp-depth/optimized-dispatch)：從機器碼確認最佳化串線式程式碼的原生堆疊上界。
9. [驗證](/zh-tw/porting/lisp-depth/verification)：測試、變異、審核、測試語料、效能與中斷。
10. [限制與待決問題](/zh-tw/porting/lisp-depth/open-questions)：這項工作刻意保留的部分，以及過程中發現的問題。

## 術語

| 術語 | 本文含義 |
| --- | --- |
| 深度 | 形式巢狀的層數：`(f (f (f x)))` 的深度為 3 |
| 寬度 | 一個形式包含的運算元或子句數量：含 100,000 個引數的 `and` 很寬，但並不深 |
| 資料物件轉換 | 把 Lisp 值（`read` 的回傳值或巨集展開結果）轉換為編譯器的 `Form` 樹 |
| 編譯步驟 | 編譯器對形式的一次遞迴呼叫（`Vm::expr`、`Vm::expr_value`）。普通呼叫每層消耗一步；編譯器重寫的形式會消耗更多步驟 |
| 預留區 | 步驟原地執行前，原生堆疊必須保留的可用空間 |
| 區段 | 剩餘空間小於預留區時，`stacker` 切換過去作為堆疊使用的一塊堆積記憶體；在 Windows 上是 fiber 的堆疊，會整體認可 |
| 策略限制 | Romacs 選擇的固定、有文件且可捕捉的限制，在所有環境中一致 |
| 緊急保護 | 在原生堆疊耗盡前拒絕繼續執行，僅作為防護保留；處於支援深度內的普通輸入不應觸發它 |

## 關鍵數字

| 探測（最佳化建置） | 之前：1 MiB 執行緒 | 之前：64 MiB 執行緒 | 之後：所有執行緒 |
| --- | --- | --- | --- |
| 對 `1+` 巢狀執行 `eval` | 1,216 | 22,912 | 16,192 |
| 對 `progn` 巢狀執行 `eval` | 1,216 | 35,200 | 16,192 |
| 寬 `cond` | 4,864 個子句 | 32,512 | 達到 1.5 GB 探測上限前為 692,224 |
| 寬 `and` | 3,520 個引數 | 7,840，隨後記憶體耗盡；100,000 會終止處理程序 | 一百萬個引數耗時 1.53 秒 |
| GNU Emacs 31.1，對 `1+` 巢狀執行 `eval` | 1,576（`excessive-lisp-nesting`） | | |

16,192 是探測程式透過二分搜尋得到的限制，誤差在 2% 以內（見[深度量測](/zh-tw/porting/lisp-depth/measurements)）。

---

<small>更多見：[上游 Romacs v0.3.0][v030] `a1abcc8d` · [GNU Emacs 鏡像][gnu] `d12a1f9f` · [Neomacs][neo] `221bc13a`</small>

[v030]: https://github.com/romacs-org/romacs/tree/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c
[gnu]: https://github.com/emacs-mirror/emacs/tree/d12a1f9ff0f7e51b8984dc649951a0fa7fecc798
[neo]: https://github.com/eval-exec/neomacs/tree/221bc13a4142737cafd8138ca108851645ea25c5
