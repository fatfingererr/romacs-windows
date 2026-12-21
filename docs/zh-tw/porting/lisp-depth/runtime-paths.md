# Romacs 的原生堆疊消耗路徑

Romacs 會先編譯每個形式，再加以執行。只要該管線的某個步驟或其產生的程式碼在 Rust 中遞迴，就會消耗原生堆疊。本頁依據上游 v0.3.0 加 Windows 移植的程式碼梳理這些路徑，並說明計數與成長變更前後的各項邊界。

## 形式如何執行

1. **讀取。** 文字變成 Lisp 資料物件（`reader/parse.rs`、`form_inner`）。
2. **資料物件轉換。** 資料物件變成編譯器的 `Form`（`reader/mod.rs`、`datum_form`），或由編譯器原地讀取（*節點路徑*，`node.rs`、`expr_value`）。
3. **巨集展開。** 巨集在此過程中展開；以 Lisp 撰寫的展開器會在新引擎中執行。
4. **編譯。** 編譯器（`compile.rs`、`expr`）把形式轉換為串線式程式碼。
5. **執行。** 串線式程式碼在 `threaded/` 中執行：每條指令的處理函式透過尾端呼叫交接給下一條。Lisp 呼叫 Lisp 會壓入顯式 VM 框架（`mutator_rest.frames`）；只有經由原生程式碼再回傳 Lisp 的呼叫（呼叫 Lisp 的基本函式、`load`、`eval`、巨集展開器）才會在原生堆疊上啟動另一個引擎。

以下所有內容都受兩個事實影響。第一，**Lisp 遞迴不是原生遞迴**：函式自我呼叫一百萬次消耗的是堆積，而不是堆疊。第二，**每個形式在執行前都會經過兩次 Rust 遞迴**，一次轉換、一次編譯，因此*形式*深度不同於*呼叫鏈*深度，原本是一個原生堆疊問題。

## 十四條路徑

| # | 路徑 | 位置 | 構成 | 之前的邊界 | 之前在所有執行緒上相同嗎？ | 之後 |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | 讀取器 | [`reader/parse.rs`][parse] | Rust 遞迴，`stacker::maybe_grow`（512 KiB 預留區、2 MiB 區段） | 256 層，`(invalid-read-syntax "reader nesting limit exceeded at byte N")` | 是 | 不變：上游有文件的策略限制 |
| 2 | 資料物件轉為 `Form` | [`reader/mod.rs`][readermod] `datum_form` | Rust 遞迴；成長至 256 層；之後不再成長，由 `native_stack_room`（剩餘 128 KiB）決定 | "source nesting limit exceeded" | **否**：256 KiB 時 928 層、1 MiB 時 1,156 層、8 MiB 時 3,952 層、64 MiB 時 16,960 層（開發建置） | 計至 16,384，每層成長 |
| 3 | 巨集展開 | `expand.rs`、[`loader/toplevel.rs`][toplevel] | 編譯器中透過新引擎執行 Lisp；最上層使用帶計數器和空間檢查的迴圈 | 128 層最上層巢狀展開，空間不足時更少 | 最上層為否 | 計數器不變；空間檢查保留為緊急保護 |
| 4 | 編譯器遍歷 | [`compile.rs`][compile] `expr`、[`node.rs`][node] `expr_value` | Rust 遞迴；在下游額度用盡前使用區段（從編譯起點向下最多 9 MiB），之後由剩餘空間決定 | "native stack exhausted while compiling Lisp" | **否**：8 MiB 時 2,800 層、64 MiB 時 11,584 層（開發建置） | 計至 16,384 個步驟，每步成長 |
| 4a | 寬度變成深度 | [`expand/flow.rs`][flow] `Form` 路徑上的 `cond`、`and_or` | 含 N 個子句的 `cond` 變成 N 層巢狀 `if`；含 N 個引數的 `and` 或 `or` 也一樣，並在每層複製剩餘引數 | 同路徑 4 | 否：256 KiB 時 `cond` 為 2,104 個子句，64 MiB 時為 14,464 個；`and`/`or` 的記憶體隨寬度平方成長 | 使用迴圈，與節點路徑原本的做法相同（[`node/control.rs`][control] `expr_cond`、`short_circuit`） |
| 5 | 位元組碼編譯 | GNU 的 `bytecomp.el`，作為 Lisp 執行 | Lisp 遞迴 | `max-lisp-eval-depth` | 是 | 不變 |
| 6 | VM 分派 | `threaded/` | 處理函式透過尾端呼叫交接；Windows 上每 512 tick 輪詢並回傳驅動器 | 由輪詢與尾端呼叫決定 | 需在最佳化建置上驗證 | 已透過讀取最佳化機器碼驗證；見 [Windows 最佳化建置的指令分派](/zh-tw/porting/lisp-depth/optimized-dispatch) |
| 7 | Lisp 呼叫框架 | [`threaded/frames.rs`][frames] | 顯式 VM 框架；`depth_room` 先檢查計數器，再檢查原生堆疊底線 | `max-lisp-eval-depth`，然後 `excessive-lisp-nesting` | 是：所有測試堆疊上都可達到 1,048,576 層呼叫，約使用 439 MB 堆積 | 不變 |
| 8 | 動態與詞法繫結 | 框架與暫存器 | 顯式結構 | 記憶體 | 是 | 不變 |
| 9 | 非區域離開 | `threaded/unwind.rs` | 透過引擎回傳一個 `Escape` | 無 | 是 | 不變 |
| 10 | 原生基本函式呼叫 | `prims/`、`prim/leaf/` | 葉節點基本函式執行後回傳；呼叫 Lisp 的基本函式回傳延續 | 無 | 是 | 不變 |
| 11 | Lisp → 原生程式碼 → Lisp | [`threaded/entry.rs`][entry] `execute_entry` | 原生堆疊上的新引擎；剩餘空間不足 256 KiB 時使用新的 2 MiB 區段 | `max-lisp-eval-depth`，然後是記憶體 | 是：所有堆疊上 `mapcar` 遞迴均達 753,664 層，隨後觸及 1.5 GB 探測上限 | 不變 |
| 12 | GC 根與追蹤 | `gc/`、`handle.rs`、`brand.rs` | 精確根；以工作列表標記；不掃描原生堆疊 | 無 | 是：所有環境中都能回收 1,048,576 層的列表 | 不變 |
| 13 | 印出 | [`eval_data/print_body.rs`][print] | Rust 遞迴 | 100 層，"print nesting limit exceeded" | 是 | 不變：已記錄與 GNU（200）的差異 |
| 13 | `equal` | [`hash/equal.rs`][equal] | car 上遞迴、cdr 上迴圈，深度超過 10 後使用配對表 | 200，"Stack overflow in equal"（沿用 GNU） | 是 | 不變 |
| 13 | `sxhash` | `hash/keys.rs` | 深度 3、長度 7（沿用 GNU） | | 是 | 不變 |
| 13 | `copy-tree` | `lisp/subr.el` | Lisp | `max-lisp-eval-depth` | 是 | 不變 |
| 13 | `Form` 複製、字面量 | `repr.rs` `Clone`、`eval_depth::grown`、`data.rs` | Rust 遞迴，無限制成長 | 形式的深度 | 是 | 不變；現在因路徑 2 與 4 限制深度而有界 |
| 13 | `Form` 釋放 | [`repr.rs`][repr] | 編譯器產生的形式使用迴圈（`discard`）；**其他所有形式仍按普通方式遞迴釋放** | 形式的深度 | 未檢查 | 所有形式都透過迴圈釋放（`Drop for Form`） |
| 13 | 遍歷形式 | 反引號的 `process`（`expand.rs`）、原始碼快取的 `contains_identity`、`collect_symbols`、`form_json`（`source_cache.rs`）、窗格標題的 `humanise_mode_name` | Rust 遞迴，不成長 | 形式的深度 | 未檢查 | 逐層成長；快取不為深度超過 256 的形式產生戳記 |
| 14 | 離開與輪詢 | `threaded/poll.rs`、`quit/poll.rs` | 引擎每 `POLL_TICKS` 輪詢；Rust 迴圈呼叫 `native_poll` | | 是 | 不變；編譯器自身迴圈仍不輪詢 |

**保留的緊急保護。** 引擎的原生堆疊底線（`depth_room_cold`、`poll_resume`）、[`eval_depth.rs`][evaldepth] 中 128 KiB 的 `NATIVE_STACK_HEADROOM`、最上層展開空間檢查，以及執行緒堆疊邊界未知時的 "native stack exhausted while compiling Lisp"。路徑 2、3、4 改由計數器約束後，普通輸入不再由這些保護決定是否接受。

**這項工作之前就已經正確的部分。** 讀取器的成長、資料物件轉換至 256 層、求值器的顯式框架、回收器的工作列表與精確根，以及重入時使用的新區段。它們在任何探測中都沒有失敗或當機。

## 實際的問題是什麼

1. **路徑 2、4、4a**：形式是否被接受，取決於執行執行緒剩餘多少原生堆疊。
2. **路徑 6**：Windows 最佳化程式碼的原生堆疊上界依賴輪詢回傳，以及編譯器在處理函式之間產生 `jmp`；此前尚未在 v0.3.0 建置上檢查。
3. **路徑 13，釋放與遍歷**：當路徑 2 與 4 會提前阻止深層形式時沒有問題；但固定為 16,384 的限制讓深層形式也能在小堆疊執行緒上通過後，就不再安全。
4. **並非原生堆疊問題，但限制低於 GNU**：讀取（256 對無限制）與印出（100 對 200）。在所有平台上都一致；已記錄，未變更。

---

<small>更多見：[上游 `romacs-vm` 原始碼][vmsrc] `a1abcc8d`</small>

[vmsrc]: https://github.com/romacs-org/romacs/tree/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src
[parse]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/reader/parse.rs
[readermod]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/reader/mod.rs
[toplevel]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/loader/toplevel.rs
[compile]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/compile.rs
[node]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/node.rs
[flow]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/expand/flow.rs
[control]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/node/control.rs
[frames]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/threaded/frames.rs
[entry]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/threaded/entry.rs
[print]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/eval_data/print_body.rs
[equal]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/hash/equal.rs
[repr]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/repr.rs
[evaldepth]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/eval_depth.rs
