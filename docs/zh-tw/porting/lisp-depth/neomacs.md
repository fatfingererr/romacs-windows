# Neomacs：深度與原生堆疊

Neomacs 是第二個參考實作：與 Romacs 一樣，它也是以 Rust 撰寫的 Emacs Lisp 機器。本頁記錄從 [`221bc13a`][neo] 原始碼（稀疏副本：不含 `lisp/` 樹與 `neovm-worker` 原始碼）中讀取到的深層 Lisp 工作限制方式，以及其 Windows 發行版 0.0.22 在與 Romacs 相同探測下的表現。

## 摘要

Neomacs **並未**消除原生遞迴。樹遍歷求值器、讀取器、印出器和 `equal` 仍保留 Rust 遞迴；它採用 GNU 方式計算求值深度，並透過**取樣式** `stacker` 探測把求值器的遞迴移到新的堆積堆疊區段。只有一種常見形態的位元組碼間呼叫真正採用迭代，使用顯式框架向量。相對而言，其回收器使用基於精確根的工作列表，從不掃描原生堆疊。

## 讀取器

採用遞迴下降，沒有深度欄位，也沒有堆疊探測（[`value_reader/mod.rs` 1094–1155][r1094]、[1814–1875][r1814]）：`(` 呼叫 `read_list`，後者為每個元素呼叫 `read_form`（[1964–2040][r1964]）；列表*長度*由迴圈處理，*巢狀*則由遞迴處理。在讀取器與印出器中搜尋 `maybe_grow`、`stacker` 和 `remaining_stack` 均無結果。只有最外層 `load` 會在每個檔案外包一層探測（[`load/mod.rs` 2606–2613][ld2606]），無法保護檔案內的深層形式。一些輔助遍歷在某個問題指出遞迴「could exhaust the evaluator stack」（可能耗盡求值器堆疊）後改成了工作列表（[`reader/mod.rs` 1085–1140][lr1085]）。

## 求值器

`eval_sub` → `eval_cons_dispatch` → `eval_cons_form` → 特殊形式或 `apply_lambda` → 再次 `eval_sub`（[`tree_walk.rs` 110–216][tw110]）：普通遞迴，沒有彈跳床或延續。

**計數器。** `max-lisp-eval-depth` 為 1,600，`lisp-eval-depth-reserve` 為 200（[`construct.rs` 1611–1612][c1611]）；求值、`funcall` 和位元組碼 `Bcall` 共用一個 `Context::depth`；每層遞增並比較一次（[`tree_walk.rs` 258–266][tw258]）；`excessive-lisp-nesting` 附帶深度資料（[`tree_walk.rs` 274–317][tw274]）。

**取樣成長。** 深度 16 時探測一次，之後每 16 層探測一次，預留區為 128 KiB，區段為 2 MiB（[`eval/mod.rs` 321–326][em321]）。探測函式 `maybe_grow_tracking_jit_limit`（[`native_stack.rs` 117–181][ns117]）量測兩次取樣間消耗的堆疊，並把預留量提高到 `max(red_zone, 1 MiB) + 2 × interval`。其設計註解解釋了原因：固定 128 KiB 的預留區曾讓**開發建置在兩次取樣之間越過保護頁**（[`native_stack.rs` 57–75][ns57]）。成長在 `catch_unwind` 內執行 `stacker::grow`，並在每次離開時恢復 JIT 堆疊限制。從 Rust 進入的呼叫（`funcall`、`apply`、`mapcar` 式回呼、排序和 assoc 謂詞）也採用同樣的探測。

## 位元組碼

分派是在迴圈內對解碼後的 `Op` 執行 `match`（[`bytecode/vm.rs` 6202][vm6202]、[7096][vm7096]）：沒有處理函式表，也沒有尾端呼叫串線。`Op::Call` 呼叫*獲准的*位元組碼被呼叫方時，會遞增深度、計入位元組碼堆疊、壓入 `InterpreterFrame`，然後繼續外層迴圈（[`vm.rs` 7606–7741][vm7606]）：沒有 Rust 框架。註解說明了目的：GNU 在 C 堆疊上遞迴，「代價是深層 Lisp 遞迴會使該堆疊溢位，而這個迭代驅動器正是為了避免這種情況」（[`vm.rs` 1787–1791][vm1787]）。獲准條件很窄：無環境、無 `&rest`、參數在堆疊上、程式碼經過驗證（[`vm.rs` 5121–5197][vm5121]）；其他所有呼叫都會經由 Rust 遞迴（[`vm.rs` 7743–7754][vm7743]）。GNU 的 4 MiB 位元組碼堆疊被建模為位元組預算而非原生堆疊，因此 `Bytecode stack overflow` 在所有層級中都出現在相同深度（[`vm.rs` 2922–3042][vm2922]）。Cranelift JIT 葉節點函式仍使用原生遞迴，由入口檢查保護；剩餘空間低於 1 MiB 時回退到直譯器。

## 原生堆疊配置

| 機制 | 數值 |
| --- | --- |
| 求值與位元組碼入口的取樣式 `stacker` 探測 | 從深度 16 開始，每 16 層一次；預留量至少 1 MiB，可自適應；區段為 2 MiB |
| 每個載入檔案及 loadup 時的 `stacker::maybe_grow` | 128 KiB 預留區，2 MiB 區段 |
| Windows 主執行緒堆疊，由連結器旗標設定（[`build.rs` 270–272][b270]） | `/STACK:134217728`（128 MiB） |
| GUI 求值器執行緒 | 64 MiB |
| 提高 `RLIMIT_STACK`（Unix） | 128 MiB，以實際可用空間為上限 |

溢位後不會復原：在 Unix 上，真正觸及保護頁會進入 Rust std 的堆疊溢位偵測器。Neomacs 的 `.cargo/config.toml` 寫著「Conservative GC scans the main thread stack, so we avoid stacker::maybe_grow」（保守 GC 會掃描主執行緒堆疊，所以我們避免使用 stacker::maybe_grow）；這條註解已經過時，Romacs 中相同的註解也一樣。

## 印出器、`equal`、雜湊

| 函式 | 機制 | 限制 |
| --- | --- | --- |
| 印出器（[`print/mod.rs` 1891–3127][pr1891]） | Rust 遞迴；列表長度使用帶 Brent 式環偵測的迴圈 | `print-circle` 為 nil 時為 200：循環結構錯誤；為 t 時**無限制且無探測** |
| `equal`（[`value/mod.rs` 5674–5760][v5674]） | car 上遞迴、cdr 上迴圈，深度超過 10 後使用配對集合 | 200："Stack overflow in equal" |
| 用於 `equal` 表的 `sxhash` | 有界 | 深度 3、長度 7，沿用 GNU |
| `copy-keymap` | 遞迴 | 在 100 處靜默截斷 |

## 回收與銷毀

標記過程會排空灰色工作列表；cons 主鏈透過迴圈遍歷（[`gc/mark_sweep.rs` 2720–2735][gc2720]）。根從顯式堆疊列舉（[`eval/gc_pacing.rs` 199–330][gp199]）：VM 根框架、暫存值、位元組碼緩衝區、條件堆疊、specpdl、暫停執行緒和進行中的非區域離開；Rust 持有的值使用作用域影子堆疊和 RAII 根作用域。「根管理是精確的，不掃描 Rust 堆疊。」物件是單字 `Copy` 值的 arena 槽位且沒有 `Drop`，因此釋放深層結構絕不遞迴；唯一的遞迴 Rust 樹 `HashKey` 具有迭代式 `Drop`（[`value/mod.rs` 2467–2483][v2467]）。

## 實測：Windows 版 Neomacs 0.0.22

使用與 Romacs 相同的探測，以 `neomacs --batch -Q -l` 執行：

| 探測 | 預設設定 | 提高 `max-lisp-eval-depth` 後 |
| --- | --- | --- |
| 讀取巢狀列表 | **176,128，隨後處理程序因原生堆疊溢位而當機** | — |
| 對巢狀執行 `eval` | 1,576，隨後 `excessive-lisp-nesting` | 1,048,576（上限）：其堆疊在堆積上成長 |
| 一百萬寬度的 `cond`、`and`、`or` | 接受 | 接受 |
| 函式自我呼叫 | — | 692,224，隨後記憶體耗盡 |
| `mapcar` 重入 Lisp | — | 259,072，隨後記憶體耗盡 |
| 印出、`equal` | 196，隨後出現 GNU 的錯誤 | 相同 |

## 對 Romacs 的啟示

1. 「在堆積上擴展堆疊」只在設有探測的位置有效；Neomacs 正是在未探測的讀取器中當機。
2. 取樣探測需要能覆蓋兩次取樣之間堆疊消耗量的預留空間；固定預留區在 Neomacs 的開發建置中失效。Romacs 改為在**每一層**探測，代價是每層讀取一次堆疊指標，但不需要自適應預留量。
3. 建模為預算的限制（Neomacs 的位元組碼堆疊）在所有層級和系統上都一致；以剩餘堆疊為限制則不一致。這正是[計數與成長設計](/zh-tw/porting/lisp-depth/design)應用於形式深度的原則。
4. 來自顯式堆疊的精確根，讓回收器可以安全地配合堆疊切換。Romacs 原本就具備這一條件。

---

<small>更多見：[Neomacs][neo] `221bc13a`</small>

[neo]: https://github.com/eval-exec/neomacs/tree/221bc13a4142737cafd8138ca108851645ea25c5
[r1094]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/value_reader/mod.rs#L1094-L1155
[r1814]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/value_reader/mod.rs#L1814-L1875
[r1964]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/value_reader/mod.rs#L1964-L2040
[ld2606]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/lisp/load/mod.rs#L2606-L2613
[lr1085]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/lisp/reader/mod.rs#L1085-L1140
[tw110]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/tree_walk.rs#L110-L216
[c1611]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/construct.rs#L1611-L1612
[tw258]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/tree_walk.rs#L258-L266
[tw274]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/tree_walk.rs#L274-L317
[em321]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/mod.rs#L321-L326
[ns117]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/native_stack.rs#L117-L181
[ns57]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/native_stack.rs#L57-L75
[vm6202]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L6202
[vm7096]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L7096
[vm7606]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L7606-L7741
[vm1787]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L1787-L1791
[vm5121]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L5121-L5197
[vm7743]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L7743-L7754
[vm2922]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/bytecode/vm.rs#L2922-L3042
[b270]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neomacs/build.rs#L270-L272
[pr1891]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/lisp/print/mod.rs#L1891-L3127
[v5674]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-value/src/value/mod.rs#L5674-L5760
[gc2720]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-value/src/tagged/gc/mark_sweep.rs#L2720-L2735
[gp199]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-eval/src/emacs_core/runtime/eval/gc_pacing.rs#L199-L330
[v2467]: https://github.com/eval-exec/neomacs/blob/221bc13a4142737cafd8138ca108851645ea25c5/crates/neovm-value/src/value/mod.rs#L2467-L2483
